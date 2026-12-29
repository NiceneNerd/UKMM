use anyhow::Context;
use join_str::jstr;
use roead::aamp::*;
use serde::{Deserialize, Serialize};
use uk_util::OptionResultExt;

use crate::{actor::ParameterResource, prelude::*, Result, UKError};
use crate::util::DeleteMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]

pub struct ShopItem {
    pub sort: i32,
    pub num: i32,
    pub adjust_price: i32,
    pub look_get_flag: bool,
    pub amount: i32,
}

pub type ShopTable = DeleteMap<String64, ShopItem>;

fn merge_table(base: &ShopTable, diff: &ShopTable) -> ShopTable {
    base.iter()
        .chain(diff.iter())
        .map(|(name, item)| (*name, *item))
        .collect::<DeleteMap<_, _>>()
        .and_delete()
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ShopData(pub DeleteMap<String64, ShopTable>);

impl TryFrom<ParameterIO> for ShopData {
    type Error = UKError;

    fn try_from(pio: ParameterIO) -> Result<Self> {
        pio.try_into()
    }
}

impl TryFrom<&ParameterIO> for ShopData {
    type Error = UKError;

    fn try_from(pio: &ParameterIO) -> Result<Self> {
        let header = pio
            .object("Header")
            .ok_or(UKError::MissingAampKey("Shop data missing header", Box::from(None)))?;
        let tables: Vec<_> = header.iter().filter_map(|(_, v)| v.as_str().ok()).collect();
        let mut shop_tables = DeleteMap::with_capacity(tables.len());
        for table_name in tables {
            let table_obj = pio.object(table_name).ok_or_else(|| {
                UKError::MissingAampKeyD(jstr!("Table {&table_name} in shop data missing"))
            })?;
            let column_num = table_obj
                .get("ColumnNum")
                .ok_or(UKError::MissingAampKey(
                    "Shop data table missing column count",
                    Box::from(None),
                ))?
                .as_int()?;
            let process = |column_num| -> Result<_> {
                (1..=column_num)
                    .map(|i| -> Result<(String64, ShopItem)> {
                        let item_name = table_obj
                            .get(format!("ItemName{:03}", i))
                            .ok_or(UKError::MissingAampKey(
                                "Shop table missing item name",
                                Box::from(None),
                            ))?
                            .as_safe_string()?;
                        Ok((item_name, ShopItem {
                            sort: table_obj
                                .get(format!("ItemSort{:03}", i))
                                .ok_or(UKError::MissingAampKey(
                                    "Shop table missing item name",
                                    Box::from(None),
                                ))?
                                .as_int()?,
                            num: table_obj
                                .get(format!("ItemNum{:03}", i))
                                .ok_or(UKError::MissingAampKey(
                                    "Shop table missing item num",
                                    Box::from(None),
                                ))?
                                .as_int()?,
                            adjust_price: table_obj
                                .get(format!("ItemAdjustPrice{:03}", i))
                                .ok_or(UKError::MissingAampKey(
                                    "Shop table missing adjust price",
                                    Box::from(None),
                                ))?
                                .as_int()?,
                            look_get_flag: table_obj
                                .get(format!("ItemLookGetFlg{:03}", i))
                                .ok_or(UKError::MissingAampKey(
                                    "Shop table missing look get flag",
                                    Box::from(None),
                                ))?
                                .as_bool()?,
                            amount: table_obj
                                .get(format!("ItemAmount{:03}", i))
                                .ok_or(UKError::MissingAampKey(
                                    "Shop table missing item amount",
                                    Box::from(None),
                                ))?
                                .as_int()?,
                        }))
                    })
                    .collect::<Result<ShopTable>>()
            };
            shop_tables.insert(
                table_name,
                process(column_num).or_else(|e| {
                    let column_num = (table_obj.len() - 1) / 6;
                    process(column_num).context(e)
                })?,
            );
        }
        Ok(Self(shop_tables))
    }
}

impl From<ShopData> for ParameterIO {
    fn from(val: ShopData) -> ParameterIO {
        let mut pio = ParameterIO::new();
        pio.objects_mut().insert(
            "Header",
            [("TableNum".into(), Parameter::I32(val.0.len() as i32))]
                .into_iter()
                .chain(val.0.keys().enumerate().map(|(i, name)| {
                    (
                        format!("Table{:02}", i + 1),
                        Parameter::String64(Box::new(*name)),
                    )
                }))
                .collect(),
        );
        val.0
            .into_iter()
            .for_each(|(name, table)| {
                pio.objects_mut().insert(
                    name.as_str(),
                    [("ColumnNum".into(), Parameter::I32(table.len() as i32))]
                        .into_iter()
                        .chain(table.into_iter().enumerate().flat_map(|(i, (name, data))| {
                            let i = i + 1;
                            [
                                (format!("ItemSort{:03}", i), Parameter::I32(data.sort)),
                                (
                                    format!("ItemName{:03}", i),
                                    Parameter::String64(Box::new(name)),
                                ),
                                (format!("ItemNum{:03}", i), Parameter::I32(data.num)),
                                (
                                    format!("ItemAdjustPrice{:03}", i),
                                    Parameter::I32(data.adjust_price),
                                ),
                                (
                                    format!("ItemLookGetFlg{:03}", i),
                                    Parameter::Bool(data.look_get_flag),
                                ),
                                (format!("ItemAmount{:03}", i), Parameter::I32(data.amount)),
                            ]
                        }))
                        .collect(),
                );
            });
        pio
    }
}

impl Mergeable for ShopData {
    fn diff(&self, other: &Self) -> Self {
        Self(self.0.deep_diff(&other.0))
    }

    #[allow(clippy::filter_map_bool_then)]
    fn merge(&self, diff: &Self) -> Self {
        Self(self.0.deep_merge(&diff.0))
    }
}

impl ParameterResource for ShopData {
    fn path(name: &str) -> std::string::String {
        jstr!("Actor/ShopData/{name}.bshop")
    }
}

impl Resource for ShopData {
    fn from_binary(data: impl AsRef<[u8]>) -> Result<Self> {
        (&ParameterIO::from_binary(data.as_ref())?).try_into()
    }

    fn into_binary(self, _endian: Endian) -> Vec<u8> {
        ParameterIO::from(self).to_binary()
    }

    fn path_matches(path: impl AsRef<std::path::Path>) -> bool {
        path.as_ref()
            .extension()
            .and_then(|ext| ext.to_str())
            .contains(&"bshop")
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use crate::prelude::*;

    #[test]
    fn serde() {
        let actor = crate::tests::test_base_actorpack("Npc_TripMaster_00");
        let pio = roead::aamp::ParameterIO::from_binary(
            actor
                .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
                .unwrap(),
        )
        .unwrap();
        let shop = super::ShopData::try_from(&pio).unwrap();
        let data = roead::aamp::ParameterIO::from(shop.clone()).to_binary();
        let pio2 = roead::aamp::ParameterIO::from_binary(data).unwrap();
        let shop2 = super::ShopData::try_from(&pio2).unwrap();
        assert_eq!(shop, shop2);
    }

    #[test]
    fn diff() {
        let actor = crate::tests::test_base_actorpack("Npc_TripMaster_00");
        let pio = roead::aamp::ParameterIO::from_binary(
            actor
                .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
                .unwrap(),
        )
        .unwrap();
        let shop = super::ShopData::try_from(&pio).unwrap();
        let actor2 = crate::tests::test_mod_actorpack("Npc_TripMaster_00");
        let pio2 = roead::aamp::ParameterIO::from_binary(
            actor2
                .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
                .unwrap(),
        )
        .unwrap();
        let shop2 = super::ShopData::try_from(&pio2).unwrap();
        let _diff = shop.diff(&shop2);
    }

    #[test]
    fn merge() {
        let actor = crate::tests::test_base_actorpack("Npc_TripMaster_00");
        let pio = roead::aamp::ParameterIO::from_binary(
            actor
                .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
                .unwrap(),
        )
        .unwrap();
        let actor2 = crate::tests::test_mod_actorpack("Npc_TripMaster_00");
        let shop = super::ShopData::try_from(&pio).unwrap();
        let pio2 = roead::aamp::ParameterIO::from_binary(
            actor2
                .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
                .unwrap(),
        )
        .unwrap();
        let shop2 = super::ShopData::try_from(&pio2).unwrap();
        let diff = shop.diff(&shop2);
        let merged = shop.merge(&diff);
        assert_eq!(shop2, merged);
    }

    #[test]
    fn identify() {
        let path = std::path::Path::new(
            "content/Actor/Pack/Npc_TripMaster_00.sbactorpack//Actor/ShopData/Npc_TripMaster_00.\
             bshop",
        );
        assert!(super::ShopData::path_matches(path));
    }
}
