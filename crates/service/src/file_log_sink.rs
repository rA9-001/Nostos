//! A text log with a file for each day.
//!
//! A service that changes the machine has to leave a readable trail where a user can find it. The
//! journal records what changed; this records what the service was doing, including decisions
//! that changed nothing.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use nostos_core::log::{LogLevel, LogSink};
use nostos_core::{Error, Timestamp};

use crate::{complain, say};

const RETENTION: Duration = Duration::from_secs(14 * 24 * 60 * 60);

pub struct FileLogSink {
    folder: PathBuf,
    minimum: LogLevel,
    echo: bool,
}

impl FileLogSink {
    /// Also deletes the logs that are too old. `echo` repeats every line on the console.
    pub fn new(folder: PathBuf, minimum: LogLevel, echo: bool) -> Self {
        let cutoff = Timestamp::now() - RETENTION;
        for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().to_lowercase();
            let ours = name.starts_with("service-") && name.ends_with(".log");
            let written = file.metadata().and_then(|data| data.modified());
            if ours && written.is_ok_and(|written| Timestamp::from(written) < cutoff) {
                let _ = std::fs::remove_file(file.path());
            }
        }
        Self { folder, minimum, echo }
    }
}

impl LogSink for FileLogSink {
    fn log(&self, level: LogLevel, message: &str, error: Option<&Error>) {
        if level < self.minimum {
            return;
        }
        let name = match level {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        };
        let c = Timestamp::now().utc();
        let (year, month, day) = c.date();
        let time = format!("{:02}:{:02}:{:02}.{:03}", c.hour, c.minute, c.second, c.ticks / 10_000);
        let mut line = format!("{year:04}-{month:02}-{day:02} {time}Z  {name:<5}  {message}");
        if let Some(error) = error {
            line.push_str("\r\n");
            line.push_str(&error.message);
        }

        // Opened for each line. There are few, it needs no thought about midnight, and the helper
        // that installs an update can write to the same file while the service still runs. Losing
        // a line must never take down the service.
        let path = self.folder.join(format!("service-{year:04}{month:02}{day:02}.log"));
        if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(path) {
            let _ = file.write_all(format!("{line}\r\n").as_bytes());
        }
        if self.echo {
            if level == LogLevel::Error {
                complain!("{line}");
            } else {
                say!("{line}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test;
    use std::fs::File;
    use std::time::SystemTime;

    #[test]
    fn lines_look_as_they_always_have_and_quiet_ones_are_left_out() {
        let folder = test::folder("log");
        let sink = FileLogSink::new(folder.to_path_buf(), LogLevel::Info, false);
        sink.log(LogLevel::Debug, "not this", None);
        sink.log(LogLevel::Info, "starting", None);
        sink.log(LogLevel::Error, "reconcile failed", Some(&Error::other("why")));

        let files: Vec<_> = std::fs::read_dir(&*folder).unwrap().map(|f| f.unwrap().path()).collect();
        let [file] = &files[..] else { panic!("{files:?}") };
        let name = file.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("service-2") && name.ends_with(".log") && name.len() == 20, "{name}");

        let text = std::fs::read_to_string(file).unwrap();
        let lines: Vec<_> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 4, "{text}");
        let shape = |line: &str| line.replace(|c: char| c.is_ascii_digit(), "0");
        assert_eq!(shape(lines[0]), "0000-00-00 00:00:00.000Z  INFO   starting");
        assert_eq!(shape(lines[1]), "0000-00-00 00:00:00.000Z  ERROR  reconcile failed");
        assert_eq!(lines[2], "why");
    }

    #[test]
    fn logs_go_after_two_weeks_and_other_files_stay() {
        let folder = test::folder("log-old");
        let days = |n: u64| SystemTime::now() - Duration::from_secs(n * 24 * 60 * 60);
        for (name, age) in [("service-20260101.log", 15), ("service-20260103.log", 13), ("notes.log", 100)] {
            File::create(folder.join(name)).unwrap().set_modified(days(age)).unwrap();
        }
        FileLogSink::new(folder.to_path_buf(), LogLevel::Info, false);
        let mut left: Vec<_> = std::fs::read_dir(&*folder).unwrap().map(|f| f.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["notes.log", "service-20260103.log"]);
    }

    #[test]
    fn a_folder_that_is_not_there_is_not_a_reason_to_fail() {
        let folder = test::folder("log-none").join("missing");
        FileLogSink::new(folder, LogLevel::Info, false).log(LogLevel::Info, "lost", None);
    }
}
