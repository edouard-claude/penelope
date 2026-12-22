//! Conversions aux frontières de Pénélope. Les instants sont UTC, les dates civiles
//! ne deviennent des instants qu'avec un fuseau et une politique de transition.
pub use jiff::{
    SignedDuration as Duration, Span, Timestamp, ToSpan, ZonedDateTime,
    civil::{Date as NaiveDate, DateTime as NaiveDateTime, Time as NaiveTime, Weekday},
    tz::{AmbiguousOffset, TimeZone},
};
use std::{fmt, str::FromStr};

/// Identifiant IANA validé, copiable sans allouer ni retenir une chaîne utilisateur.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Tz(&'static str);

impl FromStr for Tz {
    type Err = &'static str;
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        jiff_tzdb::get(name)
            .map(|(id, _)| Self(id))
            .ok_or("fuseau IANA inconnu")
    }
}
impl fmt::Display for Tz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl Tz {
    pub const UTC: Self = Self("UTC");
    pub const REUNION: Self = Self("Indian/Reunion");
    pub const PARIS: Self = Self("Europe/Paris");
    pub fn name(self) -> &'static str {
        self.0
    }
    pub fn zone(self) -> TimeZone {
        // La même base IANA est embarquée par Jiff et utilisée à l'analyse.
        TimeZone::get(self.0).expect("fuseau IANA validé")
    }
    /// Première occurrence lors d'un repli, aucune si l'heure n'existe pas.
    pub fn earliest(self, local: NaiveDateTime) -> Option<Timestamp> {
        let at = self.zone().to_ambiguous_timestamp(local);
        if matches!(at.offset(), AmbiguousOffset::Gap { .. }) {
            return None;
        }
        at.earlier().ok()
    }
}
pub fn parse(input: &str) -> Result<Timestamp, jiff::Error> {
    input.parse()
}
pub fn millis(ms: i64) -> Option<Timestamp> {
    Timestamp::from_millisecond(ms).ok()
}
pub fn days(n: i64) -> Duration {
    Duration::from_hours(n * 24)
}
pub fn utc(local: NaiveDateTime) -> Timestamp {
    TimeZone::UTC
        .to_timestamp(local)
        .expect("date UTC représentable")
}
pub fn now_local() -> ZonedDateTime {
    ZonedDateTime::now()
}

/// Les clés SQLite et les échanges RPC gardent leur précision et leur suffixe.
pub trait InstantExt {
    fn zoned(self, tz: Tz) -> ZonedDateTime;
    fn utc_datetime(self) -> NaiveDateTime;
    fn iso_millis(self) -> String;
    fn iso_seconds(self) -> String;
    fn to_rfc3339(&self) -> String;
}
impl InstantExt for Timestamp {
    fn zoned(self, tz: Tz) -> ZonedDateTime {
        self.to_zoned_datetime(tz.zone())
    }
    fn utc_datetime(self) -> NaiveDateTime {
        TimeZone::UTC.to_datetime(self)
    }
    fn iso_millis(self) -> String {
        format!("{self:.3}")
    }
    fn iso_seconds(self) -> String {
        format!("{self:.0}")
    }
    fn to_rfc3339(&self) -> String {
        self.to_zoned_datetime(TimeZone::UTC).to_rfc3339()
    }
}
pub trait ZonedExt {
    fn to_rfc3339(&self) -> String;
}
impl ZonedExt for ZonedDateTime {
    fn to_rfc3339(&self) -> String {
        let ns = self.timestamp().as_nanosecond().rem_euclid(1_000_000_000);
        let width = if ns == 0 {
            0
        } else if ns % 1_000_000 == 0 {
            3
        } else if ns % 1000 == 0 {
            6
        } else {
            9
        };
        format!(
            "{:.*}",
            width,
            self.timestamp().display_with_offset(self.offset())
        )
    }
}

/// Horaires affichés tels qu'inscrits si aucun fuseau de lecture n'a été fourni.
pub fn wall_time(raw: &str) -> Option<NaiveDateTime> {
    let parts = jiff::fmt::temporal::DateTimeParser::new()
        .parse_pieces(raw)
        .ok()?;
    Some(parts.date().to_datetime(parts.time()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_formats_are_stable() {
        let at = parse("2026-01-01T04:05:06.007+04:00").unwrap();
        assert_eq!(at.iso_millis(), "2026-01-01T00:05:06.007Z");
        assert_eq!(at.iso_seconds(), "2026-01-01T00:05:06Z");
        assert_eq!(at.to_rfc3339(), "2026-01-01T00:05:06.007+00:00");
        assert_eq!(
            at.zoned(Tz::REUNION).to_rfc3339(),
            "2026-01-01T04:05:06.007+04:00"
        );
        assert_eq!(wall_time("2026-01-01T04:05:06+04:00").unwrap().hour(), 4);
    }
    #[test]
    fn folds_and_gaps_are_explicit() {
        let day = |month, day| NaiveDate::new(2026, month, day).unwrap().at(2, 30, 0, 0);
        assert!(Tz::PARIS.earliest(day(3, 29)).is_none());
        assert_eq!(
            Tz::PARIS.earliest(day(10, 25)),
            parse("2026-10-25T00:30:00Z").ok()
        );
        assert!("Europe/Unknown".parse::<Tz>().is_err());
    }
}
