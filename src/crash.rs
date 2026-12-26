//! What Windows and the files themselves tell about a crash.

use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

/// 2022 to 2039. Some build tools store a checksum in place of the date, which
/// rarely looks like one of these.
const SENSIBLE_DATES: Range<u32> = 1_640_995_200..2_208_988_800;

/// A crash of the game as Windows recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    pub time: String,
    /// The file whose code crashed.
    pub module: String,
    pub module_version: String,
    pub code: String,
    pub offset: String,
}

/// Looks for the newest crash of `exe_name` in the Windows event log.
#[cfg(windows)]
pub fn last_crash(exe_name: &str, within: Duration) -> Option<Crash> {
    use std::process::{Command, Stdio};
    let query = format!(
        "*[System[Provider[@Name='Application Error'] and \
         TimeCreated[timediff(@SystemTime) <= {}]] and EventData[Data='{exe_name}']]",
        within.as_millis()
    );
    let mut command = Command::new("wevtutil");
    command
        .args(["qe", "Application", "/c:1", "/rd:true", "/f:xml"])
        .arg(format!("/q:{query}"))
        .stdin(Stdio::null());
    crate::game::without_console(&mut command);
    parse(&String::from_utf8_lossy(&command.output().ok()?.stdout))
}

#[cfg(not(windows))]
pub fn last_crash(_exe_name: &str, _within: Duration) -> Option<Crash> {
    None
}

/// Reads an "Application Error" event. Its values have a fixed order and,
/// unlike its text, are the same in every language.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse(xml: &str) -> Option<Crash> {
    let time = xml.split("SystemTime=").nth(1)?;
    let time = time.get(1..)?.split(['\'', '"']).next()?;
    let values: Vec<&str> = xml
        .split("<Data")
        .skip(1)
        .map(|part| {
            let (tag, rest) = part.split_once('>').unwrap_or_default();
            if tag.ends_with('/') {
                return "";
            }
            rest.split('<').next().unwrap_or_default().trim()
        })
        .collect();
    let value = |index: usize| values.get(index).map(|text| (*text).to_owned());
    Some(Crash {
        time: time.chars().take(19).collect(),
        module: value(3)?,
        module_version: value(4)?,
        code: value(6)?,
        offset: value(7)?,
    })
}

/// When a program or DLL was built, in seconds since 1970.
pub fn build_time(path: &Path) -> Option<u32> {
    let mut start = vec![];
    File::open(path)
        .ok()?
        .take(8192)
        .read_to_end(&mut start)
        .ok()?;
    let number = |at: usize| {
        let bytes = start.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let header = usize::try_from(number(0x3C)?).ok()?;
    if start.get(header..header + 4)? != b"PE\0\0" {
        return None;
    }
    number(header + 8).filter(|time| SENSIBLE_DATES.contains(time))
}

/// A day as `2026-10-20`.
pub fn date(seconds: u32) -> String {
    let mut days = seconds / 86_400;
    let mut year = 1970;
    let is_leap = |year: u32| year.is_multiple_of(4) && !year.is_multiple_of(100);
    loop {
        // 2000 was a leap year too, and 2100 is out of reach for 32 bits.
        let length = if is_leap(year) || year == 2000 {
            366
        } else {
            365
        };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let february = if is_leap(year) || year == 2000 {
        29
    } else {
        28
    };
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!("{year}-{month:02}-{:02}", days + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'>\
        <System><Provider Name='Application Error'/><EventID>1000</EventID>\
        <TimeCreated SystemTime='2026-12-26T22:04:06.1234567Z'/></System><EventData>\
        <Data>eldenring.exe</Data><Data>2.7.2.0</Data><Data>6530a0b1</Data>\
        <Data>ersc.dll</Data><Data>0.0.0.0</Data><Data>65000000</Data>\
        <Data>c0000005</Data><Data>000000000001a2b3</Data><Data>7070</Data></EventData></Event>";

    #[test]
    fn crash_events_are_read_in_both_forms() {
        let crash = parse(EVENT).unwrap();
        assert_eq!(crash.time, "2026-12-26T22:04:06");
        assert_eq!(crash.module, "ersc.dll");
        assert_eq!(crash.code, "c0000005");
        assert_eq!(crash.offset, "000000000001a2b3");
        // Newer versions of Windows name the values.
        let named = EVENT.replace("<Data>", "<Data Name='AppName'>");
        assert_eq!(parse(&named), Some(crash));
        let empty = EVENT.replace("<Data>0.0.0.0</Data>", "<Data/>");
        assert_eq!(parse(&empty).unwrap().module, "ersc.dll");
        assert_eq!(parse(""), None);
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_709_251_199), "2024-02-29");
        assert_eq!(date(1_709_251_200), "2024-03-01");
        assert_eq!(date(1_798_761_599), "2026-12-31");
    }

    #[test]
    fn build_times_are_read_from_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.dll");
        let mut bytes = vec![0; 0x100];
        bytes[0x3C] = 0x80;
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x88..0x8C].copy_from_slice(&1_790_000_000_u32.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(build_time(&path), Some(1_790_000_000));
        bytes[0x88..0x8C].copy_from_slice(&7_u32.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(build_time(&path), None);
        std::fs::write(&path, "text").unwrap();
        assert_eq!(build_time(&path), None);
    }

    /// Not a test by itself: `windows_records_a_crash` runs it as the game.
    #[cfg(windows)]
    #[test]
    #[ignore = "crashes on purpose"]
    fn crash_on_purpose() {
        if std::env::var_os("CRASH_ON_PURPOSE").is_some() {
            std::process::abort();
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "leaves a crash in the Windows event log"]
    fn windows_records_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("elden-crash-test.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut game = std::process::Command::new(&exe);
        game.args(["crash::tests::crash_on_purpose", "--exact", "--ignored"])
            .env("CRASH_ON_PURPOSE", "1");
        crate::game::without_console(&mut game);
        assert!(!game.output().unwrap().status.success());
        let crash = (0..20).find_map(|_| {
            std::thread::sleep(Duration::from_millis(500));
            last_crash("elden-crash-test.exe", Duration::from_mins(1))
        });
        let crash = crash.expect("Windows has the crash on record");
        assert!(
            !crash.module.is_empty() && !crash.code.is_empty(),
            "{crash:?}"
        );
        println!("{crash:?}");
        assert_eq!(last_crash("another-game.exe", Duration::from_mins(1)), None);
    }
}
