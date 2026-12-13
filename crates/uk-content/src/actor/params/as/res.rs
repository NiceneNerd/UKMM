use anyhow::Context;
use roead::{aamp::ParameterList, lists, objs, params};
use serde::{Deserialize, Serialize};

use super::{ExtType, Extension, ResType};
use crate::{Result, UKError, prelude::Mergeable, util::DeleteMap};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resource {
    type_index: Option<ResType>,
    extensions: Option<DeleteMap<ExtType, Extension>>,
}

impl TryFrom<&ParameterList> for Resource {
    type Error = UKError;

    fn try_from(value: &ParameterList) -> Result<Self> {
        Ok(Self {
            // TypeIndex is validated by `Element::try_from`, but read it
            // defensively here: a malformed element must not be undefined
            // behavior.
            type_index: Some(
                value
                    .objects
                    .get("Parameters")
                    .context("Element missing Parameters")?
                    .get("TypeIndex")
                    .context("Element missing TypeIndex")?
                    .as_int::<i32>()
                    .context("Element TypeIndex must be an integer (e.g. TypeIndex: 67)")?
                    .into(),
            ),
            extensions: value
                .lists
                .get("Extend")
                .map(|pl| {
                    pl.lists
                        .iter()
                        .map(|(k, v)| Ok((k.try_into()?, (k, v).try_into()?)))
                        .collect::<Result<_>>()
                })
                .transpose()
                .context("Element has invalid Extend")?,
        })
    }
}

impl From<Resource> for ParameterList {
    fn from(value: Resource) -> Self {
        Self {
            objects: objs!(
                "Parameters" => params!(
                    "TypeIndex" => value.type_index
                        .expect("Resource TypeIndex should have been read on import")
                        .into(),
                )
            ),
            lists:   value
                .extensions
                .map(|m| {
                    lists!(
                        "Extend" => ParameterList::new().with_lists(
                            m.into_iter().map(|(_, v)| v.into())
                        )
                    )
                })
                .unwrap_or_default(),
        }
    }
}

impl Mergeable for Resource {
    #[allow(clippy::obfuscated_if_else)]
    fn diff(&self, other: &Self) -> Self {
        Self {
            type_index: other
                .type_index
                .ne(&self.type_index)
                .then_some(other.type_index)
                .unwrap_or_default(),
            extensions: other.extensions.as_ref().map(|o| {
                self.extensions
                    .as_ref()
                    .map(|s| s.diff(o))
                    .unwrap_or_else(|| o.clone())
            }),
        }
    }

    fn merge(&self, diff: &Self) -> Self {
        Self {
            type_index: diff.type_index.or(self.type_index),
            extensions: diff.extensions.as_ref().map(|d| {
                self.extensions
                    .as_ref()
                    .map(|s| s.merge(d))
                    .unwrap_or_else(|| d.clone())
            }),
        }
    }
}
