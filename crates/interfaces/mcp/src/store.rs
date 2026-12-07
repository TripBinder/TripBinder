//! Local trip files shared with the TUI and other cooperating MCP processes.

use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use fs2::FileExt;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use thiserror::Error;
use tripbinder::journey::{JourneyError, Trip};
use tripbinder_pdf::{export_trip_pdf_file, PdfError, PdfOptions};

#[derive(Clone)]
pub(super) struct Store {
    root: PathBuf,
}

pub(super) struct Snapshot {
    pub trip: Trip,
    pub version: String,
}

#[derive(Debug, Error)]
pub(super) enum StoreError {
    #[error("use a relative .{0} path inside the trip root; the parent directory must exist")]
    InvalidPath(&'static str),
    #[error("path must be a regular file, without a symbolic link")]
    InvalidFile,
    #[error("file already exists")]
    AlreadyExists,
    #[error("trip file is being edited; try again")]
    Busy,
    #[error("trip version changed; read the file again before retrying")]
    Conflict,
    #[error("{0}")]
    Edit(String),
    #[error("file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Trip(#[from] JourneyError),
    #[error(transparent)]
    Pdf(#[from] PdfError),
}

impl Store {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "trip root must be a directory",
            ));
        }
        Ok(Self { root })
    }

    fn resolve(&self, input: &str, extension: &'static str) -> Result<PathBuf, StoreError> {
        let path = Path::new(input);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
            || path.extension().and_then(|value| value.to_str()) != Some(extension)
        {
            return Err(StoreError::InvalidPath(extension));
        }
        let name = path.file_name().ok_or(StoreError::InvalidPath(extension))?;
        let parent = self
            .root
            .join(path.parent().unwrap_or_else(|| Path::new("")))
            .canonicalize()
            .map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    StoreError::InvalidPath(extension)
                } else {
                    StoreError::Io(error)
                }
            })?;
        if !parent.starts_with(&self.root) {
            return Err(StoreError::InvalidPath(extension));
        }
        let resolved = parent.join(name);
        regular_or_absent(&resolved)?;
        Ok(resolved)
    }

    pub(super) fn read(&self, path: &str) -> Result<Snapshot, StoreError> {
        read_snapshot(&self.resolve(path, "json")?)
    }

    pub(super) fn create(&self, path: &str, trip: Trip) -> Result<String, StoreError> {
        let path = self.resolve(path, "json")?;
        let _lock = lock(&path)?;
        save_trip(&path, &trip, false)
    }

    pub(super) fn update(
        &self,
        path: &str,
        expected: Option<&str>,
        edit: impl FnOnce(&mut Trip) -> Result<(), String>,
    ) -> Result<String, StoreError> {
        let path = self.resolve(path, "json")?;
        let _lock = lock(&path)?;
        let Snapshot { mut trip, version } = read_snapshot(&path)?;
        if expected.is_some_and(|expected| expected != version) {
            return Err(StoreError::Conflict);
        }
        edit(&mut trip).map_err(StoreError::Edit)?;
        save_trip(&path, &trip, true)
    }

    pub(super) fn export_pdf(
        &self,
        input: &str,
        output: &str,
        options: &PdfOptions,
    ) -> Result<String, StoreError> {
        let Snapshot { trip, version } = self.read(input)?;
        let path = self.resolve(output, "pdf")?;
        export_trip_pdf_file(&trip, options, &path).map_err(|error| match error {
            PdfError::Io(ref cause) if cause.kind() == io::ErrorKind::AlreadyExists => {
                StoreError::AlreadyExists
            }
            error => StoreError::Pdf(error),
        })?;
        Ok(version)
    }
}

/// Return whether the private target is already a regular file.
fn regular_or_absent(path: &Path) -> Result<bool, StoreError> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() => Ok(true),
        Ok(_) => Err(StoreError::InvalidFile),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn read_snapshot(path: &Path) -> Result<Snapshot, StoreError> {
    regular_or_absent(path)?;
    let json = fs::read_to_string(path)?;
    Ok(Snapshot {
        version: revision(&json),
        trip: Trip::from_json(&json)?,
    })
}

fn revision(json: &str) -> String {
    let digest = Sha256::digest(json.as_bytes());
    let mut version = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(version, "{byte:02x}").expect("writing to a string cannot fail");
    }
    version
}

fn lock(path: &Path) -> Result<File, StoreError> {
    let mut filename = path
        .file_name()
        .expect("resolved file has a name")
        .to_owned();
    filename.push(".lock");
    let lock_path = path.with_file_name(filename);
    regular_or_absent(&lock_path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    let started = Instant::now();
    loop {
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => return Ok(file),
            Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                if started.elapsed() >= Duration::from_secs(5) {
                    return Err(StoreError::Busy);
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

fn save_trip(path: &Path, trip: &Trip, replace: bool) -> Result<String, StoreError> {
    let json = trip.to_json()?;
    let mut temporary = NamedTempFile::new_in(path.parent().expect("resolved file has a parent"))?;
    temporary.write_all(json.as_bytes())?;
    publish(temporary, path, replace)?;
    Ok(revision(&json))
}

fn publish(temporary: NamedTempFile, path: &Path, replace: bool) -> Result<(), StoreError> {
    temporary.as_file().sync_all()?;
    let result = if replace {
        regular_or_absent(path)?;
        temporary.persist(path)
    } else {
        temporary.persist_noclobber(path)
    };
    result.map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            StoreError::AlreadyExists
        } else {
            StoreError::Io(error.error)
        }
    })?;
    Ok(())
}
