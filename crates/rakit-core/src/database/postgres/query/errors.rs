use super::{INVALID, PARAMS, READ_ONLY};
use crate::database::postgres;

const BUSY: &str = "This PostgreSQL table is busy. Try again.";

pub(super) fn failed(error: tokio_postgres::Error) -> &'static str {
    if postgres::disconnected(&error) {
        return postgres::DISCONNECTED;
    }
    reason(error.code().map(|code| code.code()))
}

/// The reason for a server error, without the server's own message.
fn reason(code: Option<&str>) -> &'static str {
    match code {
        Some("25006" | "0A000") => READ_ONLY,
        Some("42P01") => "PostgreSQL could not find a referenced table or view.",
        Some("42703") => "PostgreSQL could not find a referenced column.",
        Some("42P02" | "42P18") => PARAMS,
        Some("57014") => "PostgreSQL query timed out.",
        Some(code) if code.starts_with("23") => {
            "PostgreSQL rejected the change because it violates a constraint."
        }
        Some(code) if code.starts_with("22") => "PostgreSQL rejected a value for its type.",
        _ => common_reason(code, INVALID),
    }
}

pub(super) fn write_failed(error: tokio_postgres::Error) -> &'static str {
    if postgres::disconnected(&error) {
        return postgres::DISCONNECTED;
    }
    match error.code().map(|code| code.code()) {
        Some("25006") => "This PostgreSQL database or column is read-only.",
        code => reason(code),
    }
}

pub(super) fn ddl_failed(error: tokio_postgres::Error, fallback: &'static str) -> &'static str {
    if postgres::disconnected(&error) {
        return postgres::DISCONNECTED;
    }
    ddl_reason(error.code().map(|code| code.code()), fallback)
}

fn ddl_reason(code: Option<&str>, fallback: &'static str) -> &'static str {
    match code {
        Some("57014") => "The schema change took too long and was rolled back.",
        _ => common_reason(code, fallback),
    }
}

fn common_reason(code: Option<&str>, fallback: &'static str) -> &'static str {
    match code {
        Some("55P03" | "40P01") => BUSY,
        Some("42601") => "PostgreSQL found a SQL syntax error.",
        Some("42501") => "The PostgreSQL user does not have permission to run this query.",
        _ => fallback,
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn keeps_the_reason_of_a_server_error() {
        assert_eq!(
            reason(Some("42601")),
            "PostgreSQL found a SQL syntax error."
        );
        assert_eq!(reason(Some("40P01")), BUSY);
        assert_eq!(reason(None), INVALID);
        for code in ["42601", "42501", "55P03", "40P01"] {
            assert_eq!(ddl_reason(Some(code), "fallback"), reason(Some(code)));
        }
        assert_eq!(ddl_reason(Some("42P01"), "fallback"), "fallback");
        assert_eq!(
            ddl_reason(Some("57014"), INVALID),
            "The schema change took too long and was rolled back."
        );
    }
}
