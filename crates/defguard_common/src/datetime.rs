//! UTC timestamps for Postgres `TIMESTAMP` columns and serde formats matching the old chrono output.

use std::fmt;

use time::{
    OffsetDateTime, PrimitiveDateTime, UtcOffset,
    format_description::BorrowedFormatItem,
    format_description::well_known::Rfc3339,
    macros::{datetime, format_description},
};

pub const UNIX_EPOCH: PrimitiveDateTime = datetime!(1970-01-01 0:00);

pub const DATE_FORMAT: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");

/// Current UTC time for `TIMESTAMP` columns.
#[must_use]
pub fn now_utc() -> PrimitiveDateTime {
    to_primitive_utc(OffsetDateTime::now_utc())
}

#[must_use]
pub fn to_primitive_utc(datetime: OffsetDateTime) -> PrimitiveDateTime {
    let datetime = datetime.to_offset(UtcOffset::UTC);
    PrimitiveDateTime::new(datetime.date(), datetime.time())
}

/// For `json!` values.
#[must_use]
pub fn format_rfc3339(datetime: OffsetDateTime) -> String {
    // Fails only for years outside 0..=9999.
    datetime
        .format(&Rfc3339)
        .unwrap_or_else(|_| datetime.to_string())
}

/// chrono's `NaiveDateTime` format: fraction only when non-zero, as 3, 6 or 9 digits.
struct Naive(PrimitiveDateTime);

impl fmt::Display for Naive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let datetime = self.0;
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            datetime.year(),
            u8::from(datetime.month()),
            datetime.day(),
            datetime.hour(),
            datetime.minute(),
            datetime.second()
        )?;
        let nanos = datetime.nanosecond();
        if nanos == 0 {
            Ok(())
        } else if nanos.is_multiple_of(1_000_000) {
            write!(f, ".{:03}", nanos / 1_000_000)
        } else if nanos.is_multiple_of(1000) {
            write!(f, ".{:06}", nanos / 1000)
        } else {
            write!(f, ".{nanos:09}")
        }
    }
}

/// For `json!` values.
#[must_use]
pub fn format_naive(datetime: PrimitiveDateTime) -> String {
    Naive(datetime).to_string()
}

/// Accepts `T` or a space as the separator.
pub fn parse_naive(value: &str) -> Result<PrimitiveDateTime, time::error::Parse> {
    let format = format_description!(
        "[year]-[month]-[day][first [T][ ]][hour]:[minute]:[second][optional [.[subsecond]]]"
    );
    PrimitiveDateTime::parse(value, format)
}

/// Serde in chrono's `NaiveDateTime` format.
pub mod serde_naive {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use time::PrimitiveDateTime;

    pub fn serialize<S: Serializer>(
        value: &PrimitiveDateTime,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&super::Naive(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PrimitiveDateTime, D::Error> {
        let value = String::deserialize(deserializer)?;
        super::parse_naive(&value).map_err(D::Error::custom)
    }

    /// Needs `#[serde(default)]` so a missing field becomes `None`.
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

/// Serde as `YYYY-MM-DD`.
pub mod serde_date {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _, ser::Error as _};
    use time::Date;

    use super::DATE_FORMAT;

    pub fn serialize<S: Serializer>(value: &Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.format(DATE_FORMAT).map_err(S::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Date, D::Error> {
        let value = String::deserialize(deserializer)?;
        Date::parse(&value, DATE_FORMAT).map_err(D::Error::custom)
    }
}

/// Serde as RFC 3339.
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
        let value = String::deserialize(deserializer)?;
        OffsetDateTime::parse(&value, &Rfc3339).map_err(D::Error::custom)
    }

    /// Needs `#[serde(default)]` so a missing field becomes `None`.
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
    fn serde_modules_round_trip() {
        #[derive(Debug, PartialEq, serde::Deserialize, serde::Serialize)]
        struct Sample {
            #[serde(with = "serde_naive")]
            naive: PrimitiveDateTime,
            #[serde(default, with = "serde_naive::option")]
            naive_opt: Option<PrimitiveDateTime>,
            #[serde(with = "serde_rfc3339")]
            offset: OffsetDateTime,
            #[serde(with = "serde_date")]
            date: time::Date,
        }

        let sample = Sample {
            naive: datetime!(2024-05-06 07:08:09.120),
            naive_opt: None,
            offset: datetime!(2024-05-06 07:08:09 UTC),
            date: time::macros::date!(2024 - 05 - 06),
        };
        let json = serde_json::to_string(&sample).unwrap();
        assert_eq!(
            json,
            r#"{"naive":"2024-05-06T07:08:09.120","naive_opt":null,"offset":"2024-05-06T07:08:09Z","date":"2024-05-06"}"#
        );
        assert_eq!(serde_json::from_str::<Sample>(&json).unwrap(), sample);

        let without_optional = r#"{"naive":"2024-05-06T07:08:09.120","offset":"2024-05-06T07:08:09Z","date":"2024-05-06"}"#;
        assert_eq!(
            serde_json::from_str::<Sample>(without_optional).unwrap(),
            sample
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
    }
}
