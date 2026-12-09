// src/validators/column/date_format.rs

use crate::validators::{ValidationReport, ValidationResult, Validator};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use polars::prelude::*;

/// A value matches when it parses as a datetime, a date, or a time in `format`.
///
/// `NaiveDateTime` alone rejects date-only formats such as `%Y-%m-%d`
/// ("input is not enough for unique date and time"), which made every row of
/// a plain date column fail.
fn matches_format(val: &str, format: &str) -> bool {
    NaiveDateTime::parse_from_str(val, format).is_ok()
        || NaiveDate::parse_from_str(val, format).is_ok()
        || NaiveTime::parse_from_str(val, format).is_ok()
}

pub struct DateFormatValidator {
    pub format: String,
}

impl Validator for DateFormatValidator {
    fn name(&self) -> &'static str {
        "DateFormat"
    }

    fn validate(&self, df: &DataFrame, column_name: &str) -> ValidationResult<ValidationReport> {
        let series = df.column(column_name)?;

        if let Ok(utf8_chunked) = series.str() {
            let bad_count = utf8_chunked
                .into_iter()
                .filter(|opt_val| {
                    if let Some(val) = opt_val {
                        !matches_format(val, &self.format)
                    } else {
                        false // Null values don't fail a format match
                    }
                })
                .count();

            if bad_count > 0 {
                Ok(ValidationReport {
                    status: "fail",
                    details: Some(format!("bad_count={}, format={}", bad_count, self.format)),
                })
            } else {
                Ok(ValidationReport {
                    status: "pass",
                    details: None,
                })
            }
        } else {
            Ok(ValidationReport {
                status: "skipped",
                details: Some("column is not a string type".to_string()),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_str_df(values: &[Option<&str>]) -> DataFrame {
        let s = Series::new("col".into(), values.to_vec());
        DataFrame::new(vec![s.into()]).unwrap()
    }

    #[test]
    fn passes_when_all_values_match_format() {
        let df = make_str_df(&[Some("2024-01-01 12:00:00"), Some("1999-12-31 23:59:59")]);
        let validator = DateFormatValidator {
            format: "%Y-%m-%d %H:%M:%S".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
        assert!(report.details.is_none());
    }

    #[test]
    fn fails_when_some_values_do_not_match_format() {
        let df = make_str_df(&[
            Some("2024-01-01 12:00:00"),
            Some("not-a-date"),
            Some("2024/01/01 12:00:00"),
        ]);
        let validator = DateFormatValidator {
            format: "%Y-%m-%d %H:%M:%S".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "fail");
        assert!(report.details.unwrap().contains("bad_count=2"));
    }

    #[test]
    fn ignores_null_values() {
        let df = make_str_df(&[Some("2024-01-01 12:00:00"), None]);
        let validator = DateFormatValidator {
            format: "%Y-%m-%d %H:%M:%S".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn passes_on_empty_column() {
        let s: Series = Series::new("col".into(), Vec::<Option<&str>>::new());
        let df = DataFrame::new(vec![s.into()]).unwrap();
        let validator = DateFormatValidator {
            format: "%Y-%m-%d %H:%M:%S".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn skips_on_non_string_column() {
        let s = Series::new("col".into(), &[1, 2, 3]);
        let df = DataFrame::new(vec![s.into()]).unwrap();
        let validator = DateFormatValidator {
            format: "%Y-%m-%d %H:%M:%S".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "skipped");
        assert!(report.details.unwrap().contains("not a string"));
    }

    #[test]
    fn date_only_format_accepts_valid_dates() {
        // Regression: NaiveDateTime alone rejected every value for `%Y-%m-%d`.
        let df = make_str_df(&[Some("2024-01-05"), Some("2024-12-31"), None]);
        let v = DateFormatValidator {
            format: "%Y-%m-%d".to_string(),
        };
        let r = v.validate(&df, "col").unwrap();
        assert_eq!(r.status, "pass", "{:?}", r.details);
    }

    #[test]
    fn date_only_format_rejects_impossible_dates() {
        let df = make_str_df(&[Some("2024-02-30"), Some("2024-13-01"), Some("2024-01-05")]);
        let v = DateFormatValidator {
            format: "%Y-%m-%d".to_string(),
        };
        let r = v.validate(&df, "col").unwrap();
        assert_eq!(r.status, "fail");
        assert_eq!(r.details.as_deref(), Some("bad_count=2, format=%Y-%m-%d"));
    }

    #[test]
    fn time_only_and_datetime_formats_work() {
        let t = DateFormatValidator {
            format: "%H:%M:%S".to_string(),
        };
        assert_eq!(
            t.validate(&make_str_df(&[Some("23:59:59")]), "col")
                .unwrap()
                .status,
            "pass"
        );
        assert_eq!(
            t.validate(&make_str_df(&[Some("24:00:01")]), "col")
                .unwrap()
                .status,
            "fail"
        );
        let dt = DateFormatValidator {
            format: "%Y-%m-%dT%H:%M:%S".to_string(),
        };
        assert_eq!(
            dt.validate(&make_str_df(&[Some("2024-01-05T10:00:00")]), "col")
                .unwrap()
                .status,
            "pass"
        );
        assert_eq!(
            dt.validate(&make_str_df(&[Some("2024-01-05")]), "col")
                .unwrap()
                .status,
            "fail"
        );
    }
}
