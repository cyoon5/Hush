//! Runs the download queue, two downloads at a time.

pub mod media;
pub mod process;
pub mod tools;
mod ytdlp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use hush_core::jobs::{Job, JobState, NewTrack};
use hush_core::youtube;

use crate::error::{Error, Result};
use crate::files;
use crate::library::Library;
use process::CancelToken;
use ytdlp::Update;

const WORKERS: usize = 2;
/// How often to check whether a missing library folder is available again.
const FOLDER_CHECK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    JobsChanged,
    Progress { id: String, percent: f64 },
    LibraryChanged,
}

type Running = HashMap<String, Arc<CancelToken>>;

pub struct Downloads {
    library: Arc<Library>,
    notify: Box<dyn Fn(Event) + Send + Sync>,
    /// Also held while taking or cancelling a job, so a job can't start between the two.
    running: Mutex<Running>,
    wake: Condvar,
    recovered: Mutex<bool>,
    /// Downloads hold a read lock. Updating yt-dlp needs the write lock.
    ytdlp_in_use: RwLock<()>,
}

impl Downloads {
    pub fn start(
        library: Arc<Library>,
        notify: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        library.db.requeue_interrupted_jobs()?;
        let downloads = Arc::new(Self {
            library,
            notify: Box::new(notify),
            running: Mutex::default(),
            wake: Condvar::new(),
            recovered: Mutex::new(false),
            ytdlp_in_use: RwLock::new(()),
        });
        for number in 1..=WORKERS {
            let worker = downloads.clone();
            std::thread::Builder::new()
                .name(format!("download-{number}"))
                .spawn(move || worker.work())?;
        }
        Ok(downloads)
    }

    pub fn add(&self, link: &str) -> Result<()> {
        self.library.folder.get()?;
        let video_id = youtube::parse_video_id(link)?;
        self.library.db.enqueue(&video_id)?;
        self.jobs_changed();
        Ok(())
    }

    pub fn retry(&self, job_id: &str) -> Result<()> {
        self.library.db.retry_job(job_id)?;
        self.jobs_changed();
        Ok(())
    }

    pub fn cancel(&self, job_id: &str) -> Result<()> {
        {
            let running = self.lock_running();
            if !self.library.db.cancel_queued_job(job_id)? {
                // The worker marks the job as cancelled after its tools have stopped.
                if let Some(token) = running.get(job_id) {
                    token.cancel();
                }
            }
        }
        self.jobs_changed();
        Ok(())
    }

    pub fn clear_finished(&self) -> Result<()> {
        self.library.db.clear_finished_jobs()?;
        self.jobs_changed();
        Ok(())
    }

    pub fn update_ytdlp(&self) -> Result<String> {
        let _exclusive = self
            .ytdlp_in_use
            .try_write()
            .map_err(|_| Error::msg("Wait for your downloads to finish, then try again."))?;
        self.library.tools.update_ytdlp(&self.library.db)
    }

    /// Makes idle workers check the queue and library folder again. Taking the lock first
    /// means a worker that is about to wait can't miss this.
    pub fn wake_workers(&self) {
        let _running = self.lock_running();
        self.wake.notify_all();
    }

    fn jobs_changed(&self) {
        self.wake_workers();
        (self.notify)(Event::JobsChanged);
    }

    fn lock_running(&self) -> MutexGuard<'_, Running> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        loop {
            let (job, library_dir, token) = self.next_job();
            (self.notify)(Event::JobsChanged);
            let result = {
                let _in_use = self
                    .ytdlp_in_use
                    .read()
                    .unwrap_or_else(PoisonError::into_inner);
                self.run(&job, &library_dir, &token)
            };
            let saved = match &result {
                Ok(()) => Ok(()),
                Err(Error::Cancelled) => self.library.db.cancel_job(&job.id),
                Err(error) => self.library.db.fail_job(&job.id, &error.to_string()),
            };
            if let Err(error) = saved {
                crate::log::log!("couldn't save a download's result: {error}");
            }
            self.lock_running().remove(&job.id);
            (self.notify)(Event::JobsChanged);
            if result.is_ok() {
                (self.notify)(Event::LibraryChanged);
            }
        }
    }

    /// Waits until there is a download to run and a library folder to save it in.
    fn next_job(&self) -> (Job, PathBuf, Arc<CancelToken>) {
        loop {
            let folder = self.library.folder.get();
            if let Ok(folder) = &folder {
                self.recover_once(folder);
            }
            let mut running = self.lock_running();
            if let Ok(folder) = folder {
                match self.library.db.claim_next_job() {
                    Ok(Some(job)) => {
                        let token = Arc::new(CancelToken::default());
                        running.insert(job.id.clone(), token.clone());
                        return (job, folder, token);
                    }
                    Ok(None) => {}
                    Err(error) => crate::log::log!("couldn't read the download queue: {error}"),
                }
            }
            // Dropping the returned guard releases the lock before the next check.
            drop(self.wake.wait_timeout(running, FOLDER_CHECK));
        }
    }

    /// Runs once, as soon as the library folder is available. It finishes adding songs that
    /// were interrupted, then removes temporary files that Hush created.
    fn recover_once(&self, folder: &Path) {
        let mut recovered = self
            .recovered
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *recovered {
            return;
        }
        match self.recover(folder) {
            Ok(()) => *recovered = true,
            // Tries again at the next check.
            Err(error) => crate::log::log!("couldn't recover downloads: {error}"),
        }
    }

    fn recover(&self, folder: &Path) -> Result<()> {
        let db = &self.library.db;
        let mut changed = false;
        for (job, track) in db.finalizing_jobs()? {
            let destination = folder.join(&track.filename);
            let source = files::work_dir(folder, &job.id).join("audio.mp3");
            if !destination.exists() && self.is_expected_mp3(&source, &track) {
                files::move_new(&source, &destination)?;
            }
            if self.is_expected_mp3(&destination, &track) {
                db.finish_job(&job.id)?;
            } else {
                // Starts over and leaves any existing file alone.
                db.requeue_job(&job.id)?;
            }
            changed = true;
        }
        // No downloads have started yet, so none of these folders are in use.
        for job in db.jobs()? {
            files::remove_dir_if_present(&files::work_dir(folder, &job.id))?;
        }
        changed |= self.library.save_pending_tags();
        match self.library.rename_old_files() {
            Ok(renamed) => changed |= renamed,
            Err(error) => crate::log::log!("couldn't rename older songs: {error}"),
        }
        match self.library.import_new_files() {
            Ok(added) => changed |= added > 0,
            Err(error) => crate::log::log!("couldn't check the library folder: {error}"),
        }
        if changed {
            (self.notify)(Event::JobsChanged);
            (self.notify)(Event::LibraryChanged);
        }
        Ok(())
    }

    fn is_expected_mp3(&self, path: &Path, track: &NewTrack) -> bool {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.len() as i64 == track.size)
            && media::check_mp3(&self.library.tools, path, &CancelToken::default()).is_ok()
    }

    fn run(&self, job: &Job, folder: &Path, cancel: &CancelToken) -> Result<()> {
        let work = files::work_dir(folder, &job.id);
        files::remove_dir_if_present(&work)?;
        std::fs::create_dir_all(&work)?;
        let result = self.download(job, folder, &work, cancel);
        if let Err(error) = files::remove_dir_if_present(&work) {
            // The next start tries again.
            crate::log::log!("couldn't remove a temporary folder: {error}");
        }
        result
    }

    fn download(&self, job: &Job, folder: &Path, work: &Path, cancel: &CancelToken) -> Result<()> {
        let Library { db, tools, .. } = &*self.library;
        let set_state = |state, title: Option<&str>| {
            if let Err(error) = db.set_job_progress(&job.id, state, title) {
                crate::log::log!("couldn't save download progress: {error}");
            }
            (self.notify)(Event::JobsChanged);
        };

        let exe = tools.ytdlp(db)?;
        let mut converting = false;
        let mut last_percent = -1.0;
        let found = ytdlp::download(tools, &exe, &job.youtube_id, work, cancel, |update| {
            match update {
                Update::Found(metadata) => {
                    set_state(JobState::Downloading, Some(&metadata.title()));
                }
                // Skips tiny changes so the UI isn't flooded with updates.
                Update::Percent(percent) if (percent - last_percent).abs() >= 1.0 => {
                    last_percent = percent;
                    (self.notify)(Event::Progress {
                        id: job.id.clone(),
                        percent,
                    });
                }
                Update::Converting if !converting => {
                    converting = true;
                    set_state(JobState::Converting, None);
                }
                _ => {}
            }
        })?;

        let track_id = uuid::Uuid::new_v4().to_string();
        let (title, artist) = (found.metadata.title(), found.metadata.artist());
        let cover = found.thumbnail.and_then(|thumbnail| {
            let (cover, small) = (work.join("cover.jpg"), work.join("small.jpg"));
            // A song without artwork is better than a failed download.
            media::make_artwork(tools, &thumbnail, &cover, &small, cancel).ok()?;
            std::fs::create_dir_all(&self.library.art_dir).ok()?;
            std::fs::copy(&small, self.library.art_path(&track_id)).ok()?;
            std::fs::read(&cover).ok()
        });
        let added = self.add_to_library(
            job, folder, &found.mp3, cancel, cover, &track_id, title, artist,
        );
        if added.is_err() {
            let _ = files::remove_file_if_present(&self.library.art_path(&track_id));
        }
        added
    }

    #[allow(clippy::too_many_arguments)]
    fn add_to_library(
        &self,
        job: &Job,
        folder: &Path,
        mp3: &Path,
        cancel: &CancelToken,
        cover: Option<Vec<u8>>,
        track_id: &str,
        title: String,
        artist: String,
    ) -> Result<()> {
        let Library { db, tools, .. } = &*self.library;
        let source = hush_core::youtube::watch_url(&job.youtube_id);
        media::write_tags(mp3, &title, &artist, cover, Some(&source))?;
        let duration_ms = media::check_mp3(tools, mp3, cancel)?;
        // Makes sure the audio is on disk before the database refers to it.
        std::fs::OpenOptions::new()
            .write(true)
            .open(mp3)?
            .sync_all()?;
        let size = mp3.metadata()?.len() as i64;

        // From here, a crash can be recovered, and it's too late to cancel.
        cancel.check()?;
        let _guard = self.library.lock_files();
        let filename = self.library.free_filename(folder, &title, None)?;
        let destination = folder.join(&filename);
        db.begin_finalizing(
            &job.id,
            &NewTrack {
                id: track_id.to_string(),
                title,
                artist,
                duration_ms,
                filename,
                size,
            },
        )?;
        files::move_new(mp3, &destination)?;
        if let Err(error) = db.finish_job(&job.id) {
            // The song wasn't added, so remove the file that was just moved here. This can't
            // be someone else's file because `move_new` never overwrites.
            let _ = files::remove_file_if_present(&destination);
            return Err(error.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::tools::tests::fake_tools;
    use super::*;
    use crate::files::LibraryFolder;
    use hush_core::Db;
    use std::time::Instant;

    struct Setup {
        dir: tempfile::TempDir,
        library: Arc<Library>,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let tools = fake_tools(&data);
        let db = Db::open(&data.join("hush.db")).unwrap();
        db.set_setting("ytdlp_checked_by", hush_core::version())
            .unwrap();
        let folder = LibraryFolder::load(&db, Some(dir.path().join("Library"))).unwrap();
        let library = Arc::new(Library::new(db, folder, tools, &data));
        Setup { dir, library }
    }

    impl Setup {
        fn folder(&self) -> PathBuf {
            self.dir.path().join("Library")
        }

        fn mp3s(&self) -> Vec<PathBuf> {
            std::fs::read_dir(self.folder())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.is_file())
                .collect()
        }

        fn temp_entries(&self) -> usize {
            std::fs::read_dir(self.folder().join(".hush-tmp")).map_or(0, |d| d.count())
        }

        fn wait_for(&self, what: &str, done: impl Fn(&[Job]) -> bool) -> Vec<Job> {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let jobs = self.library.db.jobs().unwrap();
                if done(&jobs) {
                    return jobs;
                }
                assert!(Instant::now() < deadline, "timed out: {what}: {jobs:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn link(id: &str) -> String {
        youtube::watch_url(id)
    }

    #[test]
    fn downloads_a_tagged_mp3() {
        let s = setup();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let downloads =
            Downloads::start(s.library.clone(), move |e| seen.lock().unwrap().push(e)).unwrap();
        downloads.add(&link("success0001")).unwrap();
        assert!(downloads.add(&link("success0001")).is_err());
        assert!(downloads
            .add("https://evil.example/watch?v=success0001")
            .is_err());
        s.wait_for("download", |jobs| jobs[0].state == JobState::Ready);

        let track = s.library.db.tracks().unwrap().remove(0);
        assert_eq!(
            (track.title.as_str(), track.artist.as_str()),
            ("밤: 편지?", "아이유")
        );
        assert_eq!(track.filename, "밤 편지.mp3");
        assert!(
            (2900..3300).contains(&track.duration_ms),
            "{}",
            track.duration_ms
        );
        let mp3s = s.mp3s();
        assert_eq!(mp3s, [s.folder().join(&track.filename)]);
        assert_eq!(mp3s[0].metadata().unwrap().len() as i64, track.size);
        assert!(s.library.art_path(&track.id).is_file());

        let events = events.lock().unwrap();
        assert!(events.contains(&Event::LibraryChanged));
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Progress { percent, .. } if *percent == 50.0)));
    }

    #[test]
    fn failed_downloads_leave_nothing_behind() {
        let s = setup();
        let downloads = Downloads::start(s.library.clone(), |_| {}).unwrap();
        for id in ["failure0001", "nofile00001", "badfile0001", "wrongid0001"] {
            downloads.add(&link(id)).unwrap();
        }
        let jobs = s.wait_for("failures", |jobs| {
            jobs.iter().all(|job| job.state == JobState::Failed)
        });
        let error = |id: &str| {
            let job = jobs.iter().find(|job| job.youtube_id == id).unwrap();
            job.error.clone().unwrap()
        };
        assert_eq!(error("failure0001"), "This video is private.");
        assert!(error("nofile00001").contains("live streams"));
        assert!(error("wrongid0001").contains("different video"));
        assert!(!error("badfile0001").is_empty());
        assert!(s.mp3s().is_empty());
        assert_eq!(s.library.db.track_count().unwrap(), 0);
        s.wait_for("clean-up", |_| s.temp_entries() == 0);
    }

    #[test]
    fn cancelling_stops_every_process() {
        let s = setup();
        let downloads = Downloads::start(s.library.clone(), |_| {}).unwrap();
        downloads.add(&link("hang0000001")).unwrap();
        // The fake yt-dlp starts a child process and uses its process ID as the title.
        let jobs = s.wait_for("start", |jobs| jobs[0].title.is_some());
        let child: u32 = jobs[0].title.as_deref().unwrap().parse().unwrap();
        assert!(is_running(child));
        assert!(downloads.update_ytdlp().is_err(), "yt-dlp is in use");

        downloads.cancel(&jobs[0].id).unwrap();
        s.wait_for("cancel", |jobs| jobs[0].state == JobState::Cancelled);
        let deadline = Instant::now() + Duration::from_secs(5);
        while is_running(child) {
            assert!(
                Instant::now() < deadline,
                "the child process is still running"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        s.wait_for("clean-up", |_| s.temp_entries() == 0);

        downloads.retry(&jobs[0].id).unwrap();
        s.wait_for("retry", |jobs| jobs[0].state == JobState::Downloading);
        downloads.cancel(&jobs[0].id).unwrap();
        s.wait_for("second cancel", |jobs| jobs[0].state == JobState::Cancelled);
    }

    fn is_running(pid: u32) -> bool {
        let output = std::process::Command::new("tasklist")
            .args(["/NH", "/FI", &format!("PID eq {pid}")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).contains(&pid.to_string())
    }

    /// Uses the real yt-dlp and the internet, so it only runs when asked for by name:
    /// `cargo test -p hush real_download -- --ignored`. Set HUSH_TEST_DIR and HUSH_TEST_LINK.
    #[test]
    #[ignore = "uses the internet"]
    fn real_download() {
        let root = PathBuf::from(std::env::var_os("HUSH_TEST_DIR").unwrap());
        let link = std::env::var("HUSH_TEST_LINK").unwrap();
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug");
        let tools = tools::Tools::new(bundled.canonicalize().unwrap(), &data);
        let db = Db::open(&data.join("hush.db")).unwrap();
        let folder = LibraryFolder::load(&db, Some(root.join("Library"))).unwrap();
        let library = Arc::new(Library::new(db, folder, tools, &data));

        let downloads = Downloads::start(library.clone(), |e| println!("{e:?}")).unwrap();
        downloads.add(&link).unwrap();
        while library.db.has_unfinished_jobs().unwrap() {
            std::thread::sleep(Duration::from_millis(200));
        }
        let job = library.db.jobs().unwrap().remove(0);
        assert_eq!(job.state, JobState::Ready, "{:?}", job.error);
        println!("{:?}", library.db.tracks().unwrap());
    }

    /// Recreates a crash just before or just after the MP3 was moved into the library.
    fn interrupted(s: &Setup, video_id: &str, moved: bool) -> PathBuf {
        let db = &s.library.db;
        let id = db.enqueue(video_id).unwrap();
        assert_eq!(db.claim_next_job().unwrap().unwrap().id, id);
        let work = files::work_dir(&s.folder(), &id);
        std::fs::create_dir_all(&work).unwrap();
        let destination = s.folder().join(format!("{video_id}.mp3"));
        let mp3 = if moved {
            destination.clone()
        } else {
            work.join("audio.mp3")
        };
        let mut ffmpeg = std::process::Command::new(s.library.tools.path("ffmpeg"));
        ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=1"]);
        process::output(ffmpeg.arg(&mp3), &CancelToken::default()).unwrap();
        db.begin_finalizing(
            &id,
            &NewTrack {
                id: format!("track-{video_id}"),
                title: video_id.into(),
                artist: String::new(),
                duration_ms: 1000,
                filename: format!("{video_id}.mp3"),
                size: mp3.metadata().unwrap().len() as i64,
            },
        )
        .unwrap();
        destination
    }

    #[test]
    fn songs_are_recovered_after_a_crash() {
        let s = setup();
        let before_move = interrupted(&s, "failure0001", false);
        let after_move = interrupted(&s, "failure0002", true);
        // This file belongs to someone else, even though it has the name Hush planned to use.
        let conflict = interrupted(&s, "failure0003", false);
        std::fs::write(&conflict, "someone else's file").unwrap();
        let unknown = s.folder().join("my own song.mp3");
        std::fs::write(&unknown, "mine").unwrap();
        let unknown_temp = s.folder().join(".hush-tmp").join("not-from-hush");
        std::fs::create_dir_all(&unknown_temp).unwrap();

        let _downloads = Downloads::start(s.library.clone(), |_| {}).unwrap();
        // The third job starts over, and the fake yt-dlp makes that attempt fail.
        let jobs = s.wait_for("recovery", |jobs| {
            jobs.iter()
                .all(|job| matches!(job.state, JobState::Ready | JobState::Failed))
        });
        let ready = jobs.iter().filter(|job| job.state == JobState::Ready);
        assert_eq!(ready.count(), 2);
        assert_eq!(s.library.db.track_count().unwrap(), 2);
        assert!(before_move.is_file() && after_move.is_file());
        assert_eq!(
            std::fs::read_to_string(&conflict).unwrap(),
            "someone else's file"
        );
        assert_eq!(std::fs::read_to_string(&unknown).unwrap(), "mine");
        assert!(unknown_temp.is_dir());
        s.wait_for("clean-up", |_| s.temp_entries() == 1);
    }
}
