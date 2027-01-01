use std::time::{Duration, SystemTime};

use crate::iso3339::{Timestamp, date_to_days};
use crate::{Error, Result, Value, tag};

const LEAP_SECOND_DATES: [(u16, u8, u8); 27] = [
    (1972, 6, 30),
    (1972, 12, 31),
    (1973, 12, 31),
    (1974, 12, 31),
    (1975, 12, 31),
    (1976, 12, 31),
    (1977, 12, 31),
    (1978, 12, 31),
    (1979, 12, 31),
    (1981, 6, 30),
    (1982, 6, 30),
    (1983, 6, 30),
    (1985, 6, 30),
    (1987, 12, 31),
    (1989, 12, 31),
    (1990, 12, 31),
    (1992, 6, 30),
    (1993, 6, 30),
    (1994, 6, 30),
    (1995, 12, 31),
    (1997, 6, 30),
    (1998, 12, 31),
    (2005, 12, 31),
    (2008, 12, 31),
    (2012, 6, 30),
    (2015, 6, 30),
    (2016, 12, 31),
];

/// Helper for validated date/time string construction.
///
/// Wraps an RFC 3339 (an ISO 8601 profile) UTC string suitable
/// for CBOR tag 0. The string is validated on creation: the date
/// must be within `0000-01-01T00:00:00Z` to `9999-12-31T23:59:59Z`
/// after applying the time offset, and follow RFC 3339 section 5.6
/// layout.
///
/// Whole-second timestamps omit the fractional part. Sub-second
/// timestamps include only the necessary digits (1-9, no trailing
/// zeros).
///
/// CBOR::Core references section 5.6 of RFC 3339, which allows
/// leap seconds (second == 60). They are accepted only on the
/// 27 currently known leap second dates, at 23:59:60 UTC. With a
/// time offset, the same moment has another local time, such as
/// `1990-12-31T15:59:60-08:00`.
///
/// However, trying to convert a date/time value containing a
/// leap second to `SystemTime` will fail with `Err(InvalidValue)`.
///
/// Implements `TryFrom<SystemTime>` and `TryFrom<&str>`, so that
/// [`Value::date_time`] can accept both through a single
/// `TryInto<DateTime>` bound.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime(String);

impl From<DateTime> for Value<'_> {
    fn from(value: DateTime) -> Self {
        Self::tag(tag::DATE_TIME, value.0)
    }
}

/// Borrows the timestamp text rather than cloning it.
///
/// The resulting `Value::Tag` still requires a small allocation
/// for the boxed tag content; only the timestamp string itself
/// is borrowed.
impl<'a> From<&'a DateTime> for Value<'a> {
    fn from(value: &'a DateTime) -> Self {
        Self::tag(tag::DATE_TIME, value.0.as_str())
    }
}

impl TryFrom<SystemTime> for DateTime {
    type Error = Error;

    fn try_from(value: SystemTime) -> Result<Self> {
        if let Ok(time) = value.duration_since(SystemTime::UNIX_EPOCH)
            && time > Duration::from_secs(253402300799)
        {
            return Err(Error::InvalidValue);
        }

        let ts = Timestamp::try_new(value)?;
        Ok(Self(ts.to_string()))
    }
}

fn validate_date_time(s: &str) -> Result<()> {
    let ts: Timestamp = s.parse()?;

    // The time offset can move a date into another year, so all checks
    // are made in UTC.
    let minutes = ts.utc_minutes();

    if ts.second == 60 {
        let (day, minute_of_day) = (minutes.div_euclid(1440), minutes.rem_euclid(1440));

        let is_leap_second = minute_of_day == 1439
            && LEAP_SECOND_DATES
                .iter()
                .any(|&(year, month, day_of_month)| day == date_to_days(year, month.into(), day_of_month.into()));

        if !is_leap_second {
            return Err(Error::InvalidValue);
        }
    }

    // 0000-01-01T00:00:00Z to 9999-12-31T23:59:59Z
    let first_minute = date_to_days(0, 1, 1) * 1440;
    let last_minute = date_to_days(9999, 12, 31) * 1440 + 1439;

    if !(first_minute..=last_minute).contains(&minutes)
        || (minutes == last_minute && ts.second == 59 && ts.nano_seconds > 0)
    {
        return Err(Error::InvalidValue);
    }

    Ok(())
}

// `unknown_lints`: older Clippy versions, including the MSRV, do not know this lint.
#[allow(unknown_lints, clippy::try_from_instead_of_from_str)]
impl TryFrom<&str> for DateTime {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self> {
        validate_date_time(value)?;
        Ok(Self(value.to_string()))
    }
}

impl TryFrom<String> for DateTime {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        validate_date_time(&value)?;
        Ok(Self(value))
    }
}

impl TryFrom<&String> for DateTime {
    type Error = Error;

    fn try_from(value: &String) -> Result<Self> {
        validate_date_time(value)?;
        Ok(Self(value.clone()))
    }
}

impl TryFrom<Box<str>> for DateTime {
    type Error = Error;

    fn try_from(value: Box<str>) -> Result<Self> {
        validate_date_time(value.as_ref())?;
        Ok(Self(value.to_string()))
    }
}
