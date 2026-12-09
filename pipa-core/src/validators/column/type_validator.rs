// src/validators/column/type_validator.rs

use crate::validators::{ValidationReport, ValidationResult, Validator};
use polars::prelude::*;

/// Normalize a dtype name so contracts can say `int64`, `Int64`, `str`,
/// `bool` or `datetime` (matching the Python package) as well as the Polars
/// debug name (`Int64`, `String`, `Datetime(Microseconds, None)`).
fn normalize_dtype(name: &str) -> String {
    let base = name
        .split('(')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "str" | "utf8" => "string".to_string(),
        "bool" => "boolean".to_string(),
        _ => base,
    }
}

pub struct TypeValidator {
    pub dtype: String,
}

impl Validator for TypeValidator {
    fn name(&self) -> &'static str {
        "Type"
    }

    fn validate(&self, df: &DataFrame, column_name: &str) -> ValidationResult<ValidationReport> {
        let series = df.column(column_name)?;

        let actual_dtype = format!("{:?}", series.dtype());

        if normalize_dtype(&actual_dtype) == normalize_dtype(&self.dtype) {
            Ok(ValidationReport {
                status: "pass",
                details: None,
            })
        } else {
            Ok(ValidationReport {
                status: "fail",
                details: Some(format!("expected={}, actual={}", self.dtype, actual_dtype)),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_i64_df(values: &[i64]) -> DataFrame {
        let s = Series::new("col".into(), values.to_vec());
        DataFrame::new(vec![s.into()]).unwrap()
    }

    fn make_f64_df(values: &[f64]) -> DataFrame {
        let s = Series::new("col".into(), values.to_vec());
        DataFrame::new(vec![s.into()]).unwrap()
    }

    fn make_str_df(values: &[&str]) -> DataFrame {
        let s = Series::new("col".into(), values.to_vec());
        DataFrame::new(vec![s.into()]).unwrap()
    }

    #[test]
    fn passes_when_dtype_matches() {
        let df = make_i64_df(&[1, 2, 3]);
        let validator = TypeValidator {
            dtype: "Int64".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn fails_when_dtype_does_not_match() {
        let df = make_i64_df(&[1, 2, 3]);
        let validator = TypeValidator {
            dtype: "Float64".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "fail");
        assert!(report.details.unwrap().contains("expected=Float64"));
    }

    #[test]
    fn works_with_float_column() {
        let df = make_f64_df(&[1.0, 2.0, 3.0]);
        let validator = TypeValidator {
            dtype: "Float64".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn works_with_string_column() {
        let df = make_str_df(&["a", "b", "c"]);
        let validator = TypeValidator {
            dtype: "String".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "pass");
    }

    #[test]
    fn fails_on_empty_column_with_wrong_dtype() {
        let s: Series = Series::new("col".into(), Vec::<i64>::new());
        let df = DataFrame::new(vec![s.into()]).unwrap();
        let validator = TypeValidator {
            dtype: "Float64".to_string(),
        };
        let report = validator.validate(&df, "col").unwrap();
        assert_eq!(report.status, "fail");
    }

    #[test]
    fn dtype_names_are_case_insensitive_and_accept_python_aliases() {
        let ints = make_i64_df(&[1, 2]);
        for name in ["int64", "Int64", "INT64"] {
            let v = TypeValidator {
                dtype: name.to_string(),
            };
            assert_eq!(v.validate(&ints, "col").unwrap().status, "pass", "{name}");
        }
        let strs = make_str_df(&["a"]);
        for name in ["str", "string", "String", "utf8"] {
            let v = TypeValidator {
                dtype: name.to_string(),
            };
            assert_eq!(v.validate(&strs, "col").unwrap().status, "pass", "{name}");
        }
        let v = TypeValidator {
            dtype: "int32".to_string(),
        };
        assert_eq!(v.validate(&ints, "col").unwrap().status, "fail");
    }
}
