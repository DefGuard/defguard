//! Helpers for `time` types: UTC "naive" timestamps (Postgres `TIMESTAMP`) and serde formats
//! compatible with what the API exposed before (ISO 8601 without offset, and RFC 3339).

use std::fmt::Write;

use time::{
    OffsetDateTime, PrimitiveDateTime, UtcOffset,
    format_description::well_known::Rfc3339,
    macros::{datetime, format_description},
};

pub const UNIX_EPOCH: PrimitiveDateTime = datetime!(1970-01-01 0:00);

/// Current UTC time without offset, as stored in `TIMESTAMP` columns.
#[must_use]
pub fn now_utc() -> PrimitiveDateTime {
    to_primitive_utc(OffsetDateTime::now_utc())
}

/// Converts to UTC and drops the offset.
#[must_use]
pub fn to_primitive_utc(datetime: OffsetDateTime) -> PrimitiveDateTime {
    let datetime = datetime.to_offset(UtcOffset::UTC);
    PrimitiveDateTime::new(datetime.date(), datetime.time())
}

/// Postgres keeps microseconds only, so truncate to compare with values read back.
#[must_use]
pub fn trunc_micros(datetime: PrimitiveDateTime) -> PrimitiveDateTime {
    let nanos = datetime.nanosecond();
    datetime
        .replace_nanosecond(nanos - nanos % 1000)
        .expect("truncated nanoseconds are in range")
}

/// Formats as RFC 3339, e.g. for `json!` values.
#[must_use]
pub fn format_rfc3339(datetime: OffsetDateTime) -> String {
    // Only years outside 0..=9999 cannot be represented in RFC 3339.
    datetime
        .format(&Rfc3339)
        .unwrap_or_else(|_| datetime.to_string())
}

/// Formats as `YYYY-MM-DDTHH:MM:SS[.fff|.ffffff|.fffffffff]`.
#[must_use]
pub fn format_naive(datetime: PrimitiveDateTime) -> String {
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        datetime.year(),
        u8::from(datetime.month()),
        datetime.day(),
        datetime.hour(),
        datetime.minute(),
        datetime.second()
    );
    let nanos = datetime.nanosecond();
    // Writing to a String cannot fail.
    let _ = if nanos == 0 {
        Ok(())
    } else if nanos.is_multiple_of(1_000_000) {
        write!(out, ".{:03}", nanos / 1_000_000)
    } else if nanos.is_multiple_of(1000) {
        write!(out, ".{:06}", nanos / 1000)
    } else {
        write!(out, ".{nanos:09}")
    };
    out
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.f]`; a space instead of `T` is accepted too.
pub fn parse_naive(value: &str) -> Result<PrimitiveDateTime, time::error::Parse> {
    let format = format_description!(
        "[year]-[month]-[day][first [T][ ]][hour]:[minute]:[second][optional [.[subsecond]]]"
    );
    PrimitiveDateTime::parse(value, format)
}

/// Serde for `PrimitiveDateTime` as an ISO 8601 string without offset.
pub mod serde_naive {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use time::PrimitiveDateTime;

    pub fn serialize<S: Serializer>(
        value: &PrimitiveDateTime,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::format_naive(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PrimitiveDateTime, D::Error> {
        let value = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        super::parse_naive(&value).map_err(D::Error::custom)
    }

    /// Use together with `#[serde(default)]`.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};
        use time::PrimitiveDateTime;

        #[allow(clippy::ref_option)]
        pub fn serialize<S: Serializer>(
            value: &Option<PrimitiveDateTime>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => super::serialize(value, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<PrimitiveDateTime>, D::Error> {
            #[derive(Deserialize)]
            struct Wrapper(#[serde(with = "super")] PrimitiveDateTime);
            Ok(Option::<Wrapper>::deserialize(deserializer)?.map(|Wrapper(value)| value))
        }
    }
}

/// Serde for `Date` as `YYYY-MM-DD`.
pub mod serde_date {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};
    use time::{Date, format_description::BorrowedFormatItem, macros::format_description};

    const FORMAT: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");

    pub fn serialize<S: Serializer>(value: &Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.format(FORMAT).map_err(S::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Date, D::Error> {
        let value = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Date::parse(&value, FORMAT).map_err(D::Error::custom)
    }
}

/// Serde for `OffsetDateTime` as an RFC 3339 string.
pub mod serde_rfc3339 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};
    use time::OffsetDateTime;

    use super::Rfc3339;

    pub fn serialize<S: Serializer>(
        value: &OffsetDateTime,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.format(&Rfc3339).map_err(S::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<OffsetDateTime, D::Error> {
        let value = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        OffsetDateTime::parse(&value, &Rfc3339).map_err(D::Error::custom)
    }

    /// Use together with `#[serde(default)]`.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};
        use time::OffsetDateTime;

        #[allow(clippy::ref_option)]
        pub fn serialize<S: Serializer>(
            value: &Option<OffsetDateTime>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => super::serialize(value, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<OffsetDateTime>, D::Error> {
            #[derive(Deserialize)]
            struct Wrapper(#[serde(with = "super")] OffsetDateTime);
            Ok(Option::<Wrapper>::deserialize(deserializer)?.map(|Wrapper(value)| value))
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn naive_format_matches_chrono() {
        assert_eq!(
            format_naive(datetime!(2024-05-06 07:08:09)),
            "2024-05-06T07:08:09"
        );
        assert_eq!(
            format_naive(datetime!(2024-05-06 07:08:09.120)),
            "2024-05-06T07:08:09.120"
        );
        assert_eq!(
            format_naive(datetime!(2024-05-06 07:08:09.123456)),
            "2024-05-06T07:08:09.123456"
        );
        assert_eq!(
            format_naive(datetime!(2024-05-06 07:08:09.123456789)),
            "2024-05-06T07:08:09.123456789"
        );
    }

    #[test]
    fn naive_parse() {
        for (input, expected) in [
            ("2024-05-06T07:08:09", datetime!(2024-05-06 07:08:09)),
            ("2024-05-06 07:08:09", datetime!(2024-05-06 07:08:09)),
            ("2024-05-06T07:08:09.5", datetime!(2024-05-06 07:08:09.5)),
            (
                "2024-05-06T07:08:09.123456",
                datetime!(2024-05-06 07:08:09.123456),
            ),
        ] {
            assert_eq!(parse_naive(input).unwrap(), expected);
        }
        assert!(parse_naive("2024-05-06T07:08:09Z").is_err());
    }

    #[test]
    fn primitive_utc_conversion() {
        let datetime = datetime!(2024-05-06 07:08:09 +02:00);
        assert_eq!(to_primitive_utc(datetime), datetime!(2024-05-06 05:08:09));
        assert_eq!(
            trunc_micros(datetime!(2024-05-06 07:08:09.123456789)),
            datetime!(2024-05-06 07:08:09.123456)
        );
    }
}
