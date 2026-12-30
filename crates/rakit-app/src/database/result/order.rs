use super::*;
use num_bigint::BigInt;
#[cfg(target_os = "macos")]
use objc2_foundation::{NSLocale, NSRange, NSString, NSStringCompareOptions};
use std::cmp::Ordering;

struct Decimal {
    sign: i8,
    order: BigInt,
    digits: String,
}

impl Decimal {
    fn parse(value: &str) -> Option<Self> {
        let (mantissa, exponent) = value.split_once(['e', 'E']).unwrap_or((value, "0"));
        let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent_digits.is_empty() || !exponent_digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let exponent = exponent.parse::<BigInt>().ok()?;
        let unsigned = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let digits = format!("{whole}{fraction}");
        let digits = digits.trim_start_matches('0');
        let sign = if digits.is_empty() {
            0
        } else if mantissa.starts_with('-') {
            -1
        } else {
            1
        };
        Some(Self {
            sign,
            order: exponent + BigInt::from(digits.len()) - BigInt::from(fraction.len()),
            digits: digits.trim_end_matches('0').to_owned(),
        })
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.sign.cmp(&other.sign).then_with(|| {
            let magnitude = self
                .order
                .cmp(&other.order)
                .then_with(|| self.digits.cmp(&other.digits));
            match self.sign {
                -1 => magnitude.reverse(),
                1 => magnitude,
                _ => Ordering::Equal,
            }
        })
    }
}

fn matches(value: &Option<String>, filter: &Filter) -> bool {
    match (filter.operator, value) {
        (Operator::IsNull, value) => value.is_none(),
        (Operator::IsNotNull, value) => value.is_some(),
        (_, None) => false,
        (Operator::Equals, Some(value)) => *value == filter.value,
        (Operator::Contains, Some(value)) => {
            value.to_lowercase().contains(&filter.value.to_lowercase())
        }
    }
}

/// A query result is already in memory, so it is filtered and sorted here.
/// Its filters and sort name columns by position, as names may repeat.
pub(super) fn local_order(data: &sqlite::Rows, grid: &Grid) -> Vec<usize> {
    let cell = |row: usize, column: &str| {
        let column: usize = column.parse().ok()?;
        data.rows[row].get(column)
    };
    let mut order: Vec<_> = (0..data.rows.len())
        .filter(|&row| {
            grid.filters
                .iter()
                .all(|filter| cell(row, &filter.column).is_some_and(|value| matches(value, filter)))
        })
        .collect();
    if let Some(sort) = &grid.sort {
        let numeric: Option<Vec<_>> = (0..data.rows.len())
            .map(
                |row| match cell(row, &sort.column).and_then(Option::as_deref) {
                    Some(value) => Decimal::parse(value).map(Some),
                    None => Some(None),
                },
            )
            .collect();
        #[cfg(target_os = "macos")]
        let collator = numeric.is_none().then(|| {
            let code = match language() {
                Language::English => "en",
                Language::Indonesian => "id",
            };
            let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(code));
            let values: Vec<_> = (0..data.rows.len())
                .map(|row| {
                    cell(row, &sort.column)
                        .and_then(Option::as_deref)
                        .map(NSString::from_str)
                })
                .collect();
            (locale, values)
        });
        #[cfg(target_os = "linux")]
        let collator = numeric
            .is_none()
            .then(|| {
                let locale = match rakit_core::i18n::language() {
                    rakit_core::i18n::Language::English => icu_locale::locale!("en"),
                    rakit_core::i18n::Language::Indonesian => icu_locale::locale!("id"),
                };
                icu_collator::Collator::try_new(locale.into(), Default::default()).ok()
            })
            .flatten();
        order.sort_by(|&a, &b| {
            let left = cell(a, &sort.column).and_then(Option::as_deref);
            let right = cell(b, &sort.column).and_then(Option::as_deref);
            match (left, right) {
                (Some(_), Some(_)) => {
                    let order = if let Some(values) = &numeric {
                        values[a]
                            .as_ref()
                            .unwrap()
                            .compare(values[b].as_ref().unwrap())
                    } else {
                        #[cfg(target_os = "linux")]
                        {
                            collator.as_ref().map_or_else(
                                || left.cmp(&right),
                                |c| c.compare(left.unwrap(), right.unwrap()),
                            )
                        }
                        #[cfg(target_os = "macos")]
                        {
                            let (locale, values) = collator.as_ref().unwrap();
                            let left = values[a].as_ref().unwrap();
                            let right = values[b].as_ref().unwrap();
                            // The Objective-C API accepts any object, but this call always supplies an NSLocale.
                            Ordering::from(unsafe {
                                left.compare_options_range_locale(
                                    right,
                                    NSStringCompareOptions::empty(),
                                    NSRange::new(0, left.length()),
                                    Some(locale.as_ref()),
                                )
                            })
                        }
                    };
                    if sort.descending {
                        order.reverse()
                    } else {
                        order
                    }
                }
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
            }
        });
    }
    order
}
