use hamownia_infrastructure::live::BatchWriter;
use hamownia_infrastructure::session_file::{SessionFileError, SessionInfo, SessionWriter};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The file of one new session. Without a writer the session is not saved, but
/// the operator can still measure.
pub struct NewFile {
    pub path: PathBuf,
    pub writer: Result<Box<dyn BatchWriter>, SessionFileError>,
}

/// Creates a file named after the local start of the session, for example
/// `2026-12-23 14-41-12.krt`, together with its directory.
pub fn create_dated_file(directory: &Path, info: &SessionInfo) -> NewFile {
    match info.local_start() {
        Ok(start) => {
            let names = (1..).map(|number: u32| match number {
                1 => format!("{start}.krt"),
                _ => format!("{start} ({number}).krt"),
            });
            create_first_free(directory, names, info)
        }
        Err(error) => NewFile {
            path: directory.to_owned(),
            writer: Err(error),
        },
    }
}

/// Takes the first name that no file has. Existing files are never replaced.
pub fn create_first_free(
    directory: &Path,
    names: impl IntoIterator<Item = String>,
    info: &SessionInfo,
) -> NewFile {
    if let Err(error) = fs::create_dir_all(directory) {
        return NewFile {
            path: directory.to_owned(),
            writer: Err(SessionFileError::File(error)),
        };
    }
    for name in names {
        let path = directory.join(name);
        let writer = match SessionWriter::create(&path, info) {
            Err(SessionFileError::File(error)) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }
            created => created.map(|writer| Box::new(writer) as Box<dyn BatchWriter>),
        };
        return NewFile { path, writer };
    }
    NewFile {
        path: directory.to_owned(),
        writer: Err(SessionFileError::File(io::ErrorKind::AlreadyExists.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::application;
    use hamownia_infrastructure::session_file::{SessionId, read_session};
    use std::time::SystemTime;

    #[test]
    fn taken_name_gets_a_number_and_the_old_file_stays() {
        let root = std::env::temp_dir().join(format!("hamownia-{}", SessionId::new_random()));
        let directory = root.join("Hamownia").join("Sesje");
        let start = SystemTime::now();
        let sessions = [(); 3].map(|()| SessionInfo::new(application(), start, None));
        let paths = sessions.each_ref().map(|info| {
            let file = create_dated_file(&directory, info);
            assert!(file.writer.is_ok());
            file.path
        });
        let name = sessions[0].local_start().unwrap();
        let expected = ["", " (2)", " (3)"].map(|end| directory.join(format!("{name}{end}.krt")));
        assert_eq!(paths, expected);
        for (path, info) in paths.iter().zip(&sessions) {
            assert_eq!(read_session(path).unwrap().info.id, info.id);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn impossible_directory_is_an_error_of_the_file() {
        let file = std::env::temp_dir().join(format!("hamownia-{}", SessionId::new_random()));
        fs::write(&file, "").unwrap();
        let info = SessionInfo::new(application(), SystemTime::now(), None);
        let created = create_dated_file(&file.join("Sesje"), &info);
        assert!(matches!(created.writer, Err(SessionFileError::File(_))));
        fs::remove_file(&file).unwrap();
    }
}
