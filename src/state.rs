#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::{
    fs::{DirBuilder, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use crate::{
    compare::Snapshot,
    error::{Error, Result},
};

const MAX_STATE: u64 = 4 * 1024 * 1024;
const BAD_STATE: Error = Error::state(
    "Unsafe or invalid state. Check ownership, file type and private permissions in the CLI data directory.",
);
const IO_ERROR: Error =
    Error::state("Cannot access the CLI data directory. Check available space and permissions.");

pub struct State {
    path: PathBuf,
    lock: Option<File>,
}

pub struct PendingSave {
    temp: tempfile::NamedTempFile,
    state: State,
}

impl PendingSave {
    pub fn commit(self) -> Result<()> {
        self.temp.persist(&self.state.path).map_err(|_| IO_ERROR)?;
        Ok(())
    }
}

fn verify(meta: &Metadata, dir: bool) -> Result<()> {
    if (dir && !meta.is_dir()) || (!dir && !meta.is_file()) {
        return Err(BAD_STATE);
    }
    #[cfg(unix)]
    if meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
        || (!dir && meta.nlink() != 1)
    {
        return Err(BAD_STATE);
    }
    Ok(())
}

fn private_file(path: &Path, create: bool) -> Result<Option<File>> {
    match path.symlink_metadata() {
        Ok(meta) => verify(&meta, false)?,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
        }
        Err(_) => return Err(IO_ERROR),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(create).create(create);
    #[cfg(unix)]
    options
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    let file = options.open(path).map_err(|_| IO_ERROR)?;
    verify(&file.metadata().map_err(|_| IO_ERROR)?, false)?;
    Ok(Some(file))
}

impl State {
    pub fn open(snapshot: &Snapshot, save: bool) -> Result<Self> {
        let base = dirs::data_local_dir()
            .filter(|p| p.is_absolute())
            .ok_or(IO_ERROR)?;
        Self::at(&base.join(env!("CARGO_PKG_NAME")), snapshot, save)
    }

    pub(crate) fn at(dir: &Path, snapshot: &Snapshot, save: bool) -> Result<Self> {
        let path = dir.join(snapshot.filename());
        if save {
            let mut builder = DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            builder.recursive(true).create(dir).map_err(|_| IO_ERROR)?;
        }
        match dir.symlink_metadata() {
            Ok(meta) => verify(&meta, true)?,
            Err(e) if !save && e.kind() == ErrorKind::NotFound => {
                return Ok(Self { path, lock: None });
            }
            Err(_) => return Err(IO_ERROR),
        }
        let lock = if save {
            let lock = private_file(&dir.join("check.lock"), true)?.ok_or(IO_ERROR)?;
            lock.try_lock().map_err(|_| {
                Error::state(
                    "Another check is updating prices or the filesystem cannot lock the state.",
                )
            })?;
            Some(lock)
        } else {
            None
        };
        Ok(Self { path, lock })
    }

    pub fn read(&self) -> Result<Option<Snapshot>> {
        let Some(file) = private_file(&self.path, false)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(MAX_STATE + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| IO_ERROR)?;
        if bytes.len() as u64 > MAX_STATE {
            return Err(BAD_STATE);
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| BAD_STATE)
    }

    pub fn stage(self, snapshot: &Snapshot) -> Result<PendingSave> {
        if self.lock.is_none()
            || self.path.file_name().and_then(|s| s.to_str()) != Some(&snapshot.filename())
        {
            return Err(BAD_STATE);
        }
        let bytes = serde_json::to_vec(snapshot).map_err(|_| IO_ERROR)?;
        if bytes.len() as u64 > MAX_STATE {
            return Err(BAD_STATE);
        }
        let mut temp = tempfile::NamedTempFile::new_in(self.path.parent().ok_or(IO_ERROR)?)
            .map_err(|_| IO_ERROR)?;
        temp.write_all(&bytes).map_err(|_| IO_ERROR)?;
        temp.as_file().sync_all().map_err(|_| IO_ERROR)?;
        Ok(PendingSave { temp, state: self })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::snapshot;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn no_save_cannot_create_or_update_state() {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("prices");
        let data = snapshot();
        let reader = State::at(&dir, &data, false).unwrap();
        assert!(reader.read().unwrap().is_none());
        assert!(reader.stage(&data).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn writes_are_private_locked_and_replaceable() {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("prices");
        let mut data = snapshot();
        let writer = State::at(&dir, &data, true).unwrap();
        assert!(State::at(&dir, &data, true).is_err());
        assert!(writer.read().unwrap().is_none());
        writer.stage(&data).unwrap().commit().unwrap();
        data.items[0].price_cents = Some(4200);
        let writer = State::at(&dir, &data, true).unwrap();
        writer.stage(&data).unwrap().commit().unwrap();
        let writer = State::at(&dir, &data, true).unwrap();
        assert_eq!(writer.read().unwrap().unwrap().items, data.items);
        #[cfg(unix)]
        {
            assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
            assert_eq!(fs::metadata(&writer.path).unwrap().mode() & 0o777, 0o600);
        }
        drop(writer);
        assert!(State::at(&dir, &data, true).is_ok());
    }

    #[test]
    fn corrupt_state_is_not_silently_reset() {
        let temp = tempdir().unwrap();
        let data = snapshot();
        let state = State::at(&temp.path().join("prices"), &data, true).unwrap();
        state.stage(&data).unwrap().commit().unwrap();
        let state = State::at(&temp.path().join("prices"), &data, true).unwrap();
        fs::write(&state.path, b"{").unwrap();
        assert!(state.read().is_err());
        assert_eq!(fs::read(&state.path).unwrap(), b"{");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_and_broad_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempdir().unwrap();
        let target = temp.path().join("unrelated");
        fs::write(&target, "unrelated").unwrap();
        let dir = temp.path().join("prices");
        let data = snapshot();
        let writer = State::at(&dir, &data, true).unwrap();
        symlink(&target, &writer.path).unwrap();
        assert!(writer.read().is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "unrelated");
        drop(writer);
        let alias = temp.path().join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(State::at(&alias, &data, true).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(State::at(&dir, &data, true).is_err());
    }
}
