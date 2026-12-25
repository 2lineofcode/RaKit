use rakit_core::{DataDir, layout};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
    Health,
    Cpu,
    Gpu,
    Memory,
    Battery,
    Storage,
    Network,
    Fan,
}

pub fn validate_order(order: &[Metric; 8]) -> Result<(), String> {
    if order.iter().collect::<std::collections::HashSet<_>>().len() != order.len() {
        return Err("Invalid system monitor card order.".into());
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Widths {
    pub columns: Option<[u16; 6]>,
    pub kpi_width: Option<u16>,
    pub visibility: Option<Visibility>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Visibility {
    #[serde(deserialize_with = "read_hidden_columns")]
    pub hidden_columns: [bool; 5],
    pub show_kpi: bool,
}

fn read_hidden_columns<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[bool; 5], D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Columns {
        Current([bool; 5]),
        WithGpu([bool; 6]),
    }
    Ok(match Columns::deserialize(deserializer)? {
        Columns::Current(columns) => columns,
        Columns::WithGpu([memory, cpu, _, energy, pid, status]) => {
            [memory, cpu, energy, pid, status]
        }
    })
}

#[derive(Clone, Copy)]
pub enum WidthChange {
    Columns([u16; 6]),
    Kpi(Option<u16>),
    Visibility(Visibility),
}

impl WidthChange {
    fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::Columns(widths) => widths.iter().all(|width| (1..=16384).contains(width)),
            Self::Kpi(width) => width.is_none_or(|width| (1..=360).contains(&width)),
            Self::Visibility(_) => true,
        };
        valid
            .then_some(())
            .ok_or_else(|| "Invalid system monitor widths.".into())
    }
}

pub fn system_monitor_widths(data: &DataDir) -> Result<Widths, String> {
    let Some(db) = layout::open_read(data)? else {
        return Ok(Widths::default());
    };
    let row: Option<(Option<String>, Option<u16>, Option<String>)> = db
        .query_row(
            "SELECT column_widths, kpi_width, visibility FROM system_monitor_layout WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| "Unable to load system monitor widths.")?;
    let (columns, kpi_width, visibility) = row.unwrap_or_default();
    let columns = columns
        .as_deref()
        .and_then(|json| {
            serde_json::from_str::<[u16; 6]>(json).ok().or_else(|| {
                let [name, memory, cpu, _, energy, pid, status] =
                    serde_json::from_str::<[u16; 7]>(json).ok()?;
                Some([name, memory, cpu, energy, pid, status])
            })
        })
        .filter(|widths| WidthChange::Columns(*widths).validate().is_ok());
    Ok(Widths {
        columns,
        kpi_width,
        visibility: visibility
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
    })
}

pub fn save_system_monitor_widths(data: &DataDir, change: WidthChange) -> Result<(), String> {
    change.validate()?;
    let db = writable(data)?;
    match change {
            WidthChange::Columns(widths) => {
                let json = serde_json::to_string(&widths).map_err(|_| "Invalid system monitor widths.")?;
                db.execute(
                    "INSERT INTO system_monitor_layout (id, card_order, column_widths) VALUES (1, '[]', ?1)
                     ON CONFLICT(id) DO UPDATE SET column_widths = excluded.column_widths", [json])
            }
            WidthChange::Visibility(visibility) => {
                let json = serde_json::to_string(&visibility).map_err(|_| "Invalid system monitor visibility.")?;
                db.execute(
                    "INSERT INTO system_monitor_layout (id, card_order, visibility) VALUES (1, '[]', ?1)
                     ON CONFLICT(id) DO UPDATE SET visibility = excluded.visibility", [json])
            }
            WidthChange::Kpi(width) => db.execute(
                "INSERT INTO system_monitor_layout (id, card_order, kpi_width) VALUES (1, '[]', ?1)
                 ON CONFLICT(id) DO UPDATE SET kpi_width = excluded.kpi_width", [width]),
        }.map_err(|_| "Unable to save system monitor widths.")?;
    Ok(())
}

pub fn system_monitor_order(data: &DataDir) -> Result<Vec<String>, String> {
    let Some(db) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let saved: Option<String> = db
        .query_row(
            "SELECT card_order FROM system_monitor_layout WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| "Unable to load system monitor card order.")?;
    saved.map_or_else(
        || Ok(Vec::new()),
        |json| serde_json::from_str(&json).map_err(|_| "Invalid system monitor card order.".into()),
    )
}

pub fn save_system_monitor_order(data: &DataDir, order: &[Metric; 8]) -> Result<(), String> {
    validate_order(order)?;
    let db = writable(data)?;
    let json = serde_json::to_string(order).map_err(|_| "Invalid system monitor card order.")?;
    db.execute(
        "INSERT INTO system_monitor_layout (id, card_order) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET card_order = excluded.card_order",
        [json],
    )
    .map_err(|_| "Unable to save system monitor card order.")?;
    Ok(())
}

fn writable(data: &DataDir) -> Result<rusqlite::Connection, String> {
    if !data.is_writable() {
        return Err("This profile is read-only.".into());
    }
    Ok(layout::open(data)?)
}

pub const DEFAULT_ORDER: [Metric; 8] = [
    Metric::Health,
    Metric::Cpu,
    Metric::Gpu,
    Metric::Memory,
    Metric::Battery,
    Metric::Storage,
    Metric::Network,
    Metric::Fan,
];

pub fn load_order(data: &DataDir) -> Result<[Metric; 8], String> {
    let mut order = Vec::with_capacity(DEFAULT_ORDER.len());
    for metric in system_monitor_order(data)?
        .into_iter()
        .filter_map(|key| serde_json::from_value(serde_json::Value::String(key)).ok())
        .chain(DEFAULT_ORDER)
    {
        if !order.contains(&metric) {
            order.push(metric);
        }
    }
    Ok(order.try_into().unwrap_or(DEFAULT_ORDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_card_order_keeps_known_cards_and_appends_missing_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let data = DataDir::new(directory.path(), Some(&directory.path().join("profile"))).unwrap();
        layout::open(&data)
            .unwrap()
            .execute(
                "INSERT INTO system_monitor_layout (id, card_order) VALUES (1, ?1)",
                [r#"["gpu","obsolete","gpu","cpu"]"#],
            )
            .unwrap();
        assert_eq!(
            load_order(&data).unwrap(),
            [
                Metric::Gpu,
                Metric::Cpu,
                Metric::Health,
                Metric::Memory,
                Metric::Battery,
                Metric::Storage,
                Metric::Network,
                Metric::Fan,
            ]
        );
    }

    #[test]
    fn legacy_gpu_columns_and_independent_writes_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let data = DataDir::new(directory.path(), Some(&directory.path().join("profile"))).unwrap();
        let connection = layout::open(&data).unwrap();
        connection
            .execute(
                "INSERT INTO system_monitor_layout VALUES (1, '[]', ?1, NULL, ?2)",
                [
                    "[260,80,81,99,110,60,95]",
                    r#"{"hiddenColumns":[true,false,false,true,false,true],"showKpi":false}"#,
                ],
            )
            .unwrap();
        drop(connection);
        let widths = system_monitor_widths(&data).unwrap();
        assert_eq!(widths.columns, Some([260, 80, 81, 110, 60, 95]));
        assert_eq!(
            widths.visibility.unwrap().hidden_columns,
            [true, false, true, false, true]
        );

        let mut order = DEFAULT_ORDER;
        order.swap(0, 1);
        save_system_monitor_order(&data, &order).unwrap();
        save_system_monitor_widths(&data, WidthChange::Kpi(Some(250))).unwrap();
        save_system_monitor_widths(
            &data,
            WidthChange::Visibility(Visibility {
                hidden_columns: [false; 5],
                show_kpi: true,
            }),
        )
        .unwrap();
        assert_eq!(load_order(&data).unwrap(), order);
        assert_eq!(system_monitor_widths(&data).unwrap().kpi_width, Some(250));
        assert_eq!(
            system_monitor_widths(&data).unwrap().columns,
            widths.columns
        );
        assert!(save_system_monitor_order(&data, &[Metric::Cpu; 8]).is_err());
        assert!(save_system_monitor_widths(&data, WidthChange::Kpi(Some(361))).is_err());
        save_system_monitor_widths(&data, WidthChange::Kpi(None)).unwrap();
        assert_eq!(system_monitor_widths(&data).unwrap().kpi_width, None);
    }
}
