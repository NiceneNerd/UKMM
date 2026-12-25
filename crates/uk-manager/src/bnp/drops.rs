use anyhow_ext::{Context, Result};
use fs_err as fs;
use rayon::prelude::*;
use roead::aamp::{Parameter, ParameterIO, ParameterObject};
use rustc_hash::FxHashMap;
use serde::Deserialize;

use super::BnpConverter;

type DropTables = FxHashMap<String, DropTable>;
type DropDiff = FxHashMap<String, DropTables>;

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ProbabilityValue {
    Underride(String),
    Value(f32),
}

#[derive(Debug, Deserialize)]
struct DropTable {
    repeat_num_min: i32,
    repeat_num_max: i32,
    approach_type: i32,
    occurrence_speed_type: i32,
    items: FxHashMap<String, ProbabilityValue>,
}

impl BnpConverter {
    pub fn handle_drops(&self) -> Result<()> {
        let drops_path = self.current_root.join("logs/drops.json");
        if drops_path.exists() {
            log::debug!("Processing drops log");
            let text = fs::read_to_string(drops_path)?;
            let drops: DropDiff = serde_json::from_str(&text)?;
            drops
                .into_par_iter()
                .try_for_each(|(path, tables)| -> Result<()> {
                    // Only a path that actually uses UNDERRIDE needs its stock
                    // drop table; the others keep the old leniency.
                    let needs_refs = tables.values().any(|table| {
                        table
                            .items
                            .values()
                            .any(|prob| matches!(prob, ProbabilityValue::Underride(_)))
                    });
                    let ref_drop = if needs_refs {
                        let member = path.split("//").last().context("Bad drop diff")?;
                        // The underride reference is BCML's *merged* install
                        // state, which a standalone conversion does not have;
                        // a table absent from the vanilla file map just has
                        // no underride values to inherit. Anything mapped
                        // but unreadable is a broken dump and stays fatal.
                        if self.dump.has_vanilla_entry(member) {
                            let resource = self.dump.get_data(member).with_context(|| {
                                format!(
                                    "Failed to read the stock drop table for {path}, referenced \
                                     by an UNDERRIDE entry"
                                )
                            })?;
                            match resource.as_mergeable() {
                                Some(uk_content::resource::MergeableResource::DropTable(d)) => {
                                    Some(d.clone())
                                }
                                _ => {
                                    anyhow_ext::bail!(
                                        "Failed to parse the stock drop table for {path}, \
                                         referenced by an UNDERRIDE entry"
                                    )
                                }
                            }
                        } else {
                            log::warn!(
                                "No stock drop table at {member} for {path}; skipping UNDERRIDE \
                                 items"
                            );
                            None
                        }
                    } else {
                        None
                    };
                    let pio = ParameterIO::new()
                        .with_object(
                            "Header",
                            ParameterObject::new()
                                .with_parameter("TableNum", Parameter::I32(tables.len() as i32))
                                .with_parameters(tables.keys().enumerate().map(|(i, name)| {
                                    (
                                        format!("Table{:02}", i + 1),
                                        Parameter::String64(Box::new(name.as_str().into())),
                                    )
                                })),
                        )
                        .with_objects(tables.into_iter().map(|(table_name, table)| {
                            let mut pairs: Vec<(String, Parameter)> = Vec::new();
                            for (item_name, prob) in table.items {
                                let prob = match prob {
                                    ProbabilityValue::Underride(_) => {
                                        let stock_table = ref_drop
                                            .as_ref()
                                            .and_then(|r| r.0.get(table_name.as_str()));
                                        let underride = match stock_table {
                                            Some(stock_table) => {
                                                let position =
                                                    stock_table.0.iter().position(|(_, v)| {
                                                        v.as_str()
                                                            .map(|v| v == item_name)
                                                            .unwrap_or(false)
                                                    });
                                                match position {
                                                    Some(i) => {
                                                        stock_table
                                                            .0
                                                            .values()
                                                            .nth(i + 1)
                                                            .and_then(|v| v.as_f32().ok())
                                                    }
                                                    None => None,
                                                }
                                            }
                                            None => None,
                                        };
                                        match underride {
                                            Some(v) => v,
                                            None => {
                                                if stock_table.is_none() {
                                                    log::warn!(
                                                        "The stock drop table {table_name} is \
                                                         absent; skipping the UNDERRIDE item \
                                                         {item_name}"
                                                    );
                                                } else {
                                                    log::warn!(
                                                        "UNDERRIDE item {item_name} is absent \
                                                         from the stock drop table {table_name}, \
                                                         or has no numeric probability; skipping \
                                                         it"
                                                    );
                                                }
                                                continue;
                                            }
                                        }
                                    }
                                    ProbabilityValue::Value(v) => v,
                                };
                                let index = pairs.len() / 2 + 1;
                                pairs.push((
                                    format!("ItemName{index:02}"),
                                    Parameter::String64(Box::new(item_name.as_str().into())),
                                ));
                                pairs.push((
                                    format!("ItemProbability{index:02}"),
                                    Parameter::F32(prob),
                                ));
                            }
                            (
                                table_name.clone(),
                                ParameterObject::new()
                                    .with_parameter(
                                        "RepeatNumMin",
                                        Parameter::I32(table.repeat_num_min),
                                    )
                                    .with_parameter(
                                        "RepeatNumMax",
                                        Parameter::I32(table.repeat_num_max),
                                    )
                                    .with_parameter(
                                        "ApproachType",
                                        Parameter::I32(table.approach_type),
                                    )
                                    .with_parameter(
                                        "OccurrenceSpeedType",
                                        Parameter::I32(table.occurrence_speed_type),
                                    )
                                    .with_parameter(
                                        "ColumnNum",
                                        Parameter::I32(pairs.len() as i32 / 2),
                                    )
                                    .with_parameters(pairs),
                            )
                        }));
                    self.inject_into_sarc(
                        self.trim_prefixes(&path),
                        pio.to_binary(),
                        path.starts_with(self.aoc),
                    )
                    .with_context(|| format!("Failed to save drop table from diff to {path}"))?;
                    Ok(())
                })?;
        }
        Ok(())
    }
}
