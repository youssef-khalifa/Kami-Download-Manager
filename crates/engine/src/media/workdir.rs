//! The work folder of a stream download, `<name>.sluice-media` next to the target (plan C9;
//! database design, "The work folder"). The folder is the stream's journal: a part is complete
//! once its `.seg` file exists, a track once its `.part` file exists, and the output once
//! `out.<ext>` exists.
//!
//! ```text
//! v\000000.seg ...   complete parts of the main track (the video, or the only track)
//! v\000001.tmp       a part being written
//! a\000000.seg ...   complete parts of the separate audio track
//! video.tmp          the main track being appended; video.part once committed
//! audio.tmp          the audio track being appended; audio.part once committed
//! out.tmp            FFmpeg's output while it runs; out.<ext> once finished
//! ```
//!
//! Every call blocks on the disk, so the session runs them off the async threads. Only
//! regular files with these names are Sluice's: anything else in the folder stays (R3), and
//! the log says so without naming it.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use tracing::warn;

/// The work folder's name is the target's name with this extension added.
pub const MEDIA_DIR_EXTENSION: &str = "sluice-media";

/// The extensions an output can have (API design, "Output").
const OUTPUT_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "m4a", "mka", "ts", "webm", "aac", "mp3", "ac3", "ec3",
];

/// Appending copies through a buffer this large: parts are megabytes, tracks gigabytes.
const APPEND_BUFFER_BYTES: usize = 1024 * 1024;

/// The work folder's name for a stream named `file_name`.
pub fn media_dir_name(file_name: &str) -> String {
    format!("{file_name}.{MEDIA_DIR_EXTENSION}")
}

/// Whether `save_dir` has no `<file_name>.sluice-media` yet. A name whose folder exists is not
/// free (R3).
pub fn folder_free(save_dir: &Path, file_name: &str) -> bool {
    fs::symlink_metadata(save_dir.join(media_dir_name(file_name))).is_err()
}

/// A stream's tracks: the main one (the video, or the only track) and a separate audio one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Track {
    Main,
    Audio,
}

impl Track {
    fn folder(self) -> &'static str {
        match self {
            Track::Main => "v",
            Track::Audio => "a",
        }
    }

    fn stem(self) -> &'static str {
        match self {
            Track::Main => "video",
            Track::Audio => "audio",
        }
    }
}

/// What a track's folder holds, from [`WorkDir::scan`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackState {
    /// Appended and committed: its `.part` file exists, and it has no parts left.
    pub committed: bool,
    /// The complete parts, by index.
    pub done: BTreeSet<u32>,
    /// Bytes of the complete parts, or of the committed track.
    pub bytes: u64,
}

/// The work folder of one stream download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkDir {
    root: PathBuf,
}

impl WorkDir {
    /// Creates `<save_dir>\<media_dir>` and its track folders. Fails with `AlreadyExists` when
    /// the folder is there: it may be someone else's, so it is never reused (R3).
    pub fn create(save_dir: &Path, media_dir: &str) -> io::Result<WorkDir> {
        let work = WorkDir {
            root: save_dir.join(media_dir),
        };
        fs::create_dir(&work.root)?;
        // The folder is Sluice's from here: if it cannot be used, it goes.
        let made = [Track::Main, Track::Audio]
            .into_iter()
            .try_for_each(|track| fs::create_dir(work.track_folder(track)));
        if let Err(error) = made {
            if let Err(error) = work.remove() {
                warn!(%error, "a work folder that could not be prepared was left behind");
            }
            return Err(error);
        }
        Ok(work)
    }

    /// The folder an earlier start created, as the row names it. Fails with `NotFound` when it
    /// is gone, and never creates it; a missing track folder comes back. A root or a track
    /// folder that is not a real folder (a link or a junction leads elsewhere) fails with
    /// `NotADirectory`, so nothing outside the work folder is touched (R3, V9-1).
    pub fn open(save_dir: &Path, media_dir: &str) -> io::Result<WorkDir> {
        let work = WorkDir {
            root: save_dir.join(media_dir),
        };
        let real_folder = |path: &Path| -> io::Result<()> {
            if fs::symlink_metadata(path)?.is_dir() {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    "a stream's work folder holds something that is not a folder",
                ))
            }
        };
        real_folder(&work.root)?;
        for track in [Track::Main, Track::Audio] {
            let folder = work.track_folder(track);
            match fs::create_dir(&folder) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => real_folder(&folder)?,
                Err(error) => return Err(error),
            }
        }
        Ok(work)
    }

    /// The folder a row names, without looking at the disk: for clearing or removing it.
    pub fn at(save_dir: &Path, media_dir: &str) -> WorkDir {
        WorkDir {
            root: save_dir.join(media_dir),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn track_folder(&self, track: Track) -> PathBuf {
        self.root.join(track.folder())
    }

    /// Where part `index` of `track` is written.
    pub fn part_tmp(&self, track: Track, index: u32) -> PathBuf {
        self.track_folder(track).join(format!("{index:06}.tmp"))
    }

    /// Where part `index` of `track` is once complete.
    pub fn part_seg(&self, track: Track, index: u32) -> PathBuf {
        self.track_folder(track).join(format!("{index:06}.seg"))
    }

    /// The committed track: `video.part` or `audio.part`.
    pub fn track_part(&self, track: Track) -> PathBuf {
        self.root.join(format!("{}.part", track.stem()))
    }

    fn track_tmp(&self, track: Track) -> PathBuf {
        self.root.join(format!("{}.tmp", track.stem()))
    }

    /// Where FFmpeg writes.
    pub fn output_tmp(&self) -> PathBuf {
        self.root.join("out.tmp")
    }

    fn output_named(&self, extension: &str) -> PathBuf {
        self.root.join(format!("out.{extension}"))
    }

    /// Part `index` of `track` is complete: its `.tmp` file reaches the disk, then becomes its
    /// `.seg` file.
    pub fn commit_part(&self, track: Track, index: u32) -> io::Result<()> {
        let tmp = self.part_tmp(track, index);
        File::options().write(true).open(&tmp)?.sync_all()?;
        fs::rename(&tmp, self.part_seg(track, index))
    }

    /// What `track` holds, for a start that continues it. Crash leftovers go: every `.tmp`
    /// file, a half-appended track, and the parts of a committed track. Parts numbered `parts`
    /// or more belong to no part of this plan and go too.
    pub fn scan(&self, track: Track, parts: u32) -> io::Result<TrackState> {
        remove_own_file(&self.track_tmp(track))?;
        let mut state = TrackState::default();
        if let Some(size) = own_file_size(&self.track_part(track))? {
            state.committed = true;
            state.bytes = size;
        }
        let mut foreign = 0;
        for entry in read_dir_if_present(&self.track_folder(track))? {
            let entry = entry?;
            let part = part_name(&entry.file_name().to_string_lossy());
            let is_file = entry.file_type()?.is_file();
            match part {
                Some((index, PartFile::Seg)) if is_file && !state.committed && index < parts => {
                    state.done.insert(index);
                    state.bytes += entry.metadata()?.len();
                }
                Some(_) if is_file => fs::remove_file(entry.path())?,
                _ => foreign += 1,
            }
        }
        if foreign > 0 {
            warn!(
                foreign,
                "a stream's track folder holds files Sluice did not write"
            );
        }
        Ok(state)
    }

    /// Appends every part of `track`, in order, into its `.tmp` file, syncs it and commits it
    /// as the track's `.part` file. Only then are the parts deleted, so a crash at any moment
    /// leaves either every part or the committed track (E7). A missing part fails with
    /// `NotFound` and changes nothing. Returns the track's size.
    pub fn append(&self, track: Track, parts: u32) -> io::Result<u64> {
        let tmp = self.track_tmp(track);
        let appended = (|| {
            let mut out = BufWriter::with_capacity(APPEND_BUFFER_BYTES, File::create(&tmp)?);
            for index in 0..parts {
                io::copy(&mut File::open(self.part_seg(track, index))?, &mut out)?;
            }
            out.flush()?;
            out.get_ref().sync_all()
        })();
        if let Err(error) = appended {
            remove_own_file(&tmp)?;
            return Err(error);
        }
        let committed = self.track_part(track);
        fs::rename(&tmp, &committed)?;
        for index in 0..parts {
            remove_own_file(&self.part_seg(track, index))?;
        }
        Ok(fs::metadata(&committed)?.len())
    }

    /// FFmpeg's output is complete: `out.tmp` becomes `out.<extension>`, and the tracks it
    /// was made from go.
    pub fn commit_output(&self, extension: &str) -> io::Result<PathBuf> {
        let output = self.output_named(extension);
        fs::rename(self.output_tmp(), &output)?;
        for track in [Track::Main, Track::Audio] {
            remove_own_file(&self.track_part(track))?;
        }
        Ok(output)
    }

    /// Without FFmpeg, the committed main track is the output, as appended.
    pub fn keep_as_appended(&self, extension: &str) -> io::Result<PathBuf> {
        let output = self.output_named(extension);
        fs::rename(self.track_part(Track::Main), &output)?;
        Ok(output)
    }

    /// The finished output, `out.<ext>`, when there is one.
    pub fn output(&self) -> io::Result<Option<PathBuf>> {
        for extension in OUTPUT_EXTENSIONS {
            let output = self.output_named(extension);
            if own_file_size(&output)?.is_some() {
                return Ok(Some(output));
            }
        }
        Ok(None)
    }

    /// Deletes the files Sluice writes here, then the folders left empty. Anything else stays,
    /// with the folders that hold it (R3). `Ok(true)` when the whole folder is gone, including
    /// when it was gone already.
    pub fn remove(&self) -> io::Result<bool> {
        match fs::symlink_metadata(&self.root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
            Ok(metadata) if !metadata.is_dir() => return Ok(false),
            Ok(_) => {}
        }
        for track in [Track::Main, Track::Audio] {
            let folder = self.track_folder(track);
            if !fs::symlink_metadata(&folder).is_ok_and(|metadata| metadata.is_dir()) {
                continue;
            }
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                let ours = part_name(&entry.file_name().to_string_lossy()).is_some();
                if ours && entry.file_type()?.is_file() {
                    fs::remove_file(entry.path())?;
                }
            }
            remove_dir_if_empty(&folder)?;
        }
        let root_files = [Track::Main, Track::Audio]
            .into_iter()
            .flat_map(|track| [self.track_tmp(track), self.track_part(track)])
            .chain([self.output_tmp()])
            .chain(OUTPUT_EXTENSIONS.iter().map(|ext| self.output_named(ext)));
        for file in root_files {
            remove_own_file(&file)?;
        }
        let gone = remove_dir_if_empty(&self.root)?;
        if !gone {
            warn!("a stream's work folder holds files Sluice did not write; they stay");
        }
        Ok(gone)
    }
}

/// The two kinds of part file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartFile {
    Tmp,
    Seg,
}

/// `000042.seg` is part 42, complete; `000042.tmp` is part 42, being written. Any other name
/// is not a part Sluice wrote.
fn part_name(name: &str) -> Option<(u32, PartFile)> {
    let (digits, extension) = name.split_once('.')?;
    let kind = match extension {
        "seg" => PartFile::Seg,
        "tmp" => PartFile::Tmp,
        _ => return None,
    };
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, kind))
}

/// The size of the regular file at `path`, or `None` when there is none (a folder or a link
/// is not one of Sluice's files).
fn own_file_size(path: &Path) -> io::Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata.len())),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Deletes the regular file at `path`, if there is one.
fn remove_own_file(path: &Path) -> io::Result<()> {
    if own_file_size(path)?.is_some() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn read_dir_if_present(folder: &Path) -> io::Result<Vec<io::Result<fs::DirEntry>>> {
    match fs::read_dir(folder) {
        Ok(entries) => Ok(entries.collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Removes `folder` when it is empty. `Ok(false)` when something is still in it.
fn remove_dir_if_empty(folder: &Path) -> io::Result<bool> {
    match fs::remove_dir(folder) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filename::unique_name;
    use std::convert::Infallible;

    /// Writes a part as the fetcher does: into its `.tmp` file, then committed.
    fn put(work: &WorkDir, track: Track, index: u32, bytes: &[u8]) {
        fs::write(work.part_tmp(track, index), bytes).unwrap();
        work.commit_part(track, index).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_work_folder_is_created_new_next_to_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let name = media_dir_name("Talk (1080p).mp4");
        assert_eq!(name, "Talk (1080p).mp4.sluice-media");
        let work = WorkDir::create(dir.path(), &name).unwrap();
        assert_eq!(work.root(), dir.path().join(&name));
        assert_eq!(names(work.root()), ["a", "v"]);
        assert_eq!(
            work.part_seg(Track::Main, 7),
            work.root().join("v").join("000007.seg")
        );
        assert_eq!(
            work.part_tmp(Track::Audio, 99_999),
            work.root().join("a").join("099999.tmp")
        );
        assert_eq!(
            work.track_part(Track::Audio),
            work.root().join("audio.part")
        );
        assert_eq!(work.output_tmp(), work.root().join("out.tmp"));

        assert_eq!(WorkDir::open(dir.path(), &name).unwrap(), work);
        fs::remove_dir(work.root().join("a")).unwrap();
        WorkDir::open(dir.path(), &name).unwrap();
        assert!(
            work.root().join("a").is_dir(),
            "a track folder of Sluice's own folder comes back"
        );
        let gone = WorkDir::open(dir.path(), "gone.mp4.sluice-media").unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        assert!(
            !dir.path().join("gone.mp4.sluice-media").exists(),
            "opening never creates the folder"
        );
    }

    /// R3: a folder that is already there may be someone else's, so the stream takes the next
    /// free name instead.
    #[test]
    fn a_folder_sluice_did_not_create_is_never_reused() {
        let dir = tempfile::tempdir().unwrap();
        let theirs = dir.path().join("talk.mp4.sluice-media");
        fs::create_dir(&theirs).unwrap();
        fs::write(theirs.join("notes.txt"), b"someone's").unwrap();

        let error = WorkDir::create(dir.path(), "talk.mp4.sluice-media").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(names(&theirs), ["notes.txt"]);

        assert!(!folder_free(dir.path(), "talk.mp4"));
        let next = unique_name(dir.path(), "talk.mp4", |candidate| {
            Ok::<_, Infallible>(!folder_free(dir.path(), candidate))
        })
        .unwrap();
        assert_eq!(next.as_deref(), Some("talk (1).mp4"));
        WorkDir::create(dir.path(), &media_dir_name("talk (1).mp4")).unwrap();
    }

    /// V9-1: a junction put at a track folder leads elsewhere, so the folder is refused and
    /// nothing at the other end is touched (R3).
    #[test]
    fn a_track_folder_that_is_a_junction_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("000000.seg"), b"not Sluice's").unwrap();
        fs::write(elsewhere.join("000001.tmp"), b"not Sluice's either").unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        let track = work.root().join("v");
        fs::remove_dir(&track).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&track)
            .arg(&elsewhere)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");

        let error = WorkDir::open(dir.path(), "t.sluice-media").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
        assert_eq!(names(&elsewhere), ["000000.seg", "000001.tmp"]);
    }

    /// The same for the work folder itself: no track folder is made at the other end (R3).
    #[test]
    fn a_work_folder_that_is_a_junction_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("notes.txt"), b"not Sluice's").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dir.path().join("t.sluice-media"))
            .arg(&elsewhere)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");

        let error = WorkDir::open(dir.path(), "t.sluice-media").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
        assert_eq!(names(&elsewhere), ["notes.txt"]);
    }

    #[test]
    fn a_part_is_done_only_once_its_seg_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        put(&work, Track::Main, 1, b"one");
        put(&work, Track::Audio, 0, b"zero!");
        // A crash while parts 0 and 2 were being written.
        fs::write(work.part_tmp(Track::Main, 0), b"half").unwrap();
        fs::write(work.part_tmp(Track::Main, 2), b"").unwrap();

        let main = work.scan(Track::Main, 3).unwrap();
        assert_eq!(
            main,
            TrackState {
                committed: false,
                done: BTreeSet::from([1]),
                bytes: 3,
            }
        );
        assert_eq!(
            names(&work.root().join("v")),
            ["000001.seg"],
            "a .tmp file is never trusted"
        );
        let audio = work.scan(Track::Audio, 2).unwrap();
        assert_eq!(
            audio,
            TrackState {
                committed: false,
                done: BTreeSet::from([0]),
                bytes: 5,
            }
        );
    }

    #[test]
    fn append_keeps_the_order_and_then_deletes_the_parts() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        // Parts complete out of order, as the connections finish them.
        for index in [2, 0, 3, 1] {
            put(&work, Track::Main, index, format!("<{index}>").as_bytes());
        }
        let size = work.append(Track::Main, 4).unwrap();
        assert_eq!(size, 12);
        assert_eq!(
            fs::read(work.track_part(Track::Main)).unwrap(),
            b"<0><1><2><3>"
        );
        assert!(
            names(&work.root().join("v")).is_empty(),
            "the parts go once the track is committed"
        );
        assert!(!work.root().join("video.tmp").exists());
        assert_eq!(
            work.scan(Track::Main, 4).unwrap(),
            TrackState {
                committed: true,
                done: BTreeSet::new(),
                bytes: 12,
            }
        );
    }

    #[test]
    fn an_append_cut_short_is_redone_from_the_parts() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        put(&work, Track::Audio, 0, b"ab");
        put(&work, Track::Audio, 1, b"cd");
        // A crash in the middle of the append left half a track.
        fs::write(work.root().join("audio.tmp"), b"a").unwrap();
        let state = work.scan(Track::Audio, 2).unwrap();
        assert_eq!(state.done, BTreeSet::from([0, 1]));
        assert!(!work.root().join("audio.tmp").exists());
        assert_eq!(work.append(Track::Audio, 2).unwrap(), 4);

        // A crash after the commit, before every part was deleted.
        fs::write(work.part_seg(Track::Audio, 1), b"cd").unwrap();
        let state = work.scan(Track::Audio, 2).unwrap();
        assert!(state.committed);
        assert!(
            names(&work.root().join("a")).is_empty(),
            "parts left over from a committed track go"
        );
        assert_eq!(fs::read(work.track_part(Track::Audio)).unwrap(), b"abcd");
    }

    #[test]
    fn a_missing_part_stops_the_append_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        put(&work, Track::Main, 0, b"zero");
        put(&work, Track::Main, 2, b"two");
        let error = work.append(Track::Main, 3).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!work.track_part(Track::Main).exists());
        assert!(!work.root().join("video.tmp").exists());
        assert_eq!(names(&work.root().join("v")), ["000000.seg", "000002.seg"]);
    }

    #[test]
    fn the_output_replaces_the_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        assert_eq!(work.output().unwrap(), None);
        put(&work, Track::Main, 0, b"video");
        put(&work, Track::Audio, 0, b"audio");
        work.append(Track::Main, 1).unwrap();
        work.append(Track::Audio, 1).unwrap();
        fs::write(work.output_tmp(), b"joined").unwrap();
        assert_eq!(work.output().unwrap(), None, "out.tmp is not an output");

        let output = work.commit_output("mp4").unwrap();
        assert_eq!(output, work.root().join("out.mp4"));
        assert_eq!(fs::read(&output).unwrap(), b"joined");
        assert_eq!(work.output().unwrap(), Some(output));
        assert_eq!(names(work.root()), ["a", "out.mp4", "v"]);

        // Without FFmpeg, the appended track is the output.
        let single = WorkDir::create(dir.path(), "s.sluice-media").unwrap();
        put(&single, Track::Main, 0, b"ts bytes");
        single.append(Track::Main, 1).unwrap();
        let kept = single.keep_as_appended("ts").unwrap();
        assert_eq!(kept, single.root().join("out.ts"));
        assert_eq!(fs::read(&kept).unwrap(), b"ts bytes");
        assert_eq!(single.output().unwrap(), Some(kept));
        assert!(!single.track_part(Track::Main).exists());
    }

    /// R3: only what Sluice wrote is deleted; anything else stays, with its folders.
    #[test]
    fn cleanup_removes_only_what_sluice_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let work = WorkDir::create(dir.path(), "t.sluice-media").unwrap();
        put(&work, Track::Main, 0, b"zero");
        fs::write(work.part_tmp(Track::Main, 1), b"half").unwrap();
        put(&work, Track::Audio, 0, b"a");
        for name in ["video.part", "audio.tmp", "out.tmp", "out.mkv"] {
            fs::write(work.root().join(name), b"x").unwrap();
        }
        fs::write(work.root().join("notes.txt"), b"someone's").unwrap();
        fs::write(work.root().join("out.exe"), b"someone's").unwrap();
        fs::write(work.root().join("v").join("keep.me"), b"someone's").unwrap();
        // A folder named like a part is not a part Sluice wrote.
        fs::create_dir(work.root().join("v").join("000009.seg")).unwrap();

        assert!(
            !work.remove().unwrap(),
            "the folder stays for what is not Sluice's"
        );
        assert_eq!(names(work.root()), ["notes.txt", "out.exe", "v"]);
        assert_eq!(names(&work.root().join("v")), ["000009.seg", "keep.me"]);

        let clean = WorkDir::create(dir.path(), "c.sluice-media").unwrap();
        put(&clean, Track::Main, 0, b"zero");
        fs::write(clean.root().join("video.tmp"), b"x").unwrap();
        assert!(clean.remove().unwrap());
        assert!(!clean.root().exists());
        assert!(clean.remove().unwrap(), "a folder already gone is fine");
    }
}
