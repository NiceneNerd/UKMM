use std::sync::LazyLock;

use anyhow::{Context, anyhow};
use ext_bit_index::BitIndex;
use ext_blender_bone::BlenderBone;
use ext_float_array::FloatArray;
use ext_frame_ctrl::FrameCtrl;
use ext_hold_events::HoldEvents;
use ext_int_array::IntArray;
use ext_ranges::Ranges;
use ext_string_array::StringArray;
use ext_trigger_events::TriggerEvents;
use ext_type::ExtType;
use res::Resource;
//use res_asset::AssetResource;
use res_asset_ex::AssetExResource;
use res_blender::BlenderResource;
use res_children::ResourceWithChildren;
use res_selector::SelectorResource;
use res_seq_play::SequencePlayContainerResource;
use res_skel_asset::SkeletalAssetResource;
use res_type::ResType;
use roead::aamp::{Name, ParameterList};
use serde::{Deserialize, Serialize};

use crate::{Result, UKError, prelude::Mergeable, util::HashMap};

pub(crate) mod anim_seq;
mod ext_bit_index;
mod ext_blender_bone;
mod ext_float_array;
mod ext_frame_ctrl;
mod ext_hold_events;
mod ext_int_array;
mod ext_ranges;
mod ext_string_array;
mod ext_trigger_events;
mod ext_type;
mod res;
mod res_asset;
mod res_asset_ex;
mod res_blender;
mod res_children;
mod res_selector;
mod res_seq_play;
mod res_skel_asset;
mod res_type;
mod traverser;

pub(crate) fn get_child_index(hash: u32) -> Result<i32> {
    static CHILD_HASHES: LazyLock<HashMap<u32, i32>> = LazyLock::new(|| {
        minicbor_ser::from_slice(include_bytes!("../../../../data/child_hashes.bin"))
            .expect("child_hashes should not be broken")
    });
    CHILD_HASHES
        .get(&hash)
        .copied()
        .ok_or(UKError::Other("Key not of Child# format or # is above 255"))
}

pub(crate) fn get_element_index(hash: u32) -> Result<i32> {
    static ELEMENT_HASHES: LazyLock<HashMap<u32, i32>> = LazyLock::new(|| {
        minicbor_ser::from_slice(include_bytes!("../../../../data/element_hashes.bin"))
            .expect("element_hashes should not be broken")
    });
    ELEMENT_HASHES.get(&hash).copied().ok_or(UKError::Other(
        "Key not of Element# format or # is above 511",
    ))
}

pub(crate) fn get_event_index(hash: u32) -> Result<i32> {
    static EVENT_HASHES: LazyLock<HashMap<u32, i32>> = LazyLock::new(|| {
        minicbor_ser::from_slice(include_bytes!("../../../../data/event_hashes.bin"))
            .expect("event_hashes should not be broken")
    });
    EVENT_HASHES
        .get(&hash)
        .copied()
        .ok_or(UKError::Other("Key not of Event# format or # is above 255"))
}

pub(crate) fn get_range_index(hash: u32) -> Result<i32> {
    static RANGE_HASHES: LazyLock<HashMap<u32, i32>> = LazyLock::new(|| {
        minicbor_ser::from_slice(include_bytes!("../../../../data/range_hashes.bin"))
            .expect("range_hashes should not be broken")
    });
    RANGE_HASHES
        .get(&hash)
        .copied()
        .ok_or(UKError::Other("Key not of Range# format or # is above 255"))
}

pub(crate) fn get_value_index(hash: u32) -> Result<i32> {
    static VALUE_HASHES: LazyLock<HashMap<u32, i32>> = LazyLock::new(|| {
        minicbor_ser::from_slice(include_bytes!("../../../../data/value_hashes.bin"))
            .expect("value_hashes should not be broken")
    });
    VALUE_HASHES
        .get(&hash)
        .copied()
        .ok_or(UKError::Other("Key not of Value# format or # is above 255"))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Element {
    Resource(Resource),
    ResourceWithChildren(ResourceWithChildren),
    SequencePlayContainer(SequencePlayContainerResource),
    Selector(SelectorResource),
    Blender(BlenderResource),
    //Asset(AssetResource),
    AssetEx(AssetExResource),
    SkeletalAsset(SkeletalAssetResource),
}

impl TryFrom<&ParameterList> for Element {
    type Error = UKError;

    fn try_from(value: &ParameterList) -> Result<Self> {
        let type_index = value
            .objects
            .get("Parameters")
            .context("Element missing Parameters")?
            .get("TypeIndex")
            .context("Element missing TypeIndex")?
            .as_int::<i32>()
            .context("Element TypeIndex must be an integer (e.g. TypeIndex: 67)")?;
        match type_index.into() {
            ResType::AbsTemperatureBlender
            | ResType::BoneBlender
            | ResType::DiffAngleYBlender
            | ResType::DirectionAngleBlender
            | ResType::DistanceBlender
            | ResType::ForwardBentBlender
            | ResType::GroundNormalBlender
            | ResType::GroundNormalSideBlender
            | ResType::NoLoopStickAngleBlender
            | ResType::RightStickAngleBlender
            | ResType::RightStickValueBlender
            | ResType::RightStickXBlender
            | ResType::RightStickYBlender
            | ResType::SizeBlender
            | ResType::SpeedBlender
            | ResType::StickAngleBlender
            | ResType::StickValueBlender
            | ResType::StickXBlender
            | ResType::StickYBlender
            | ResType::StressBlender
            | ResType::TemperatureBlender
            | ResType::TiredBlender
            | ResType::UserAngle2Blender
            | ResType::UserAngleBlender
            | ResType::UserSpeedBlender
            | ResType::WallAngleBlender
            | ResType::WeightBlender
            | ResType::WindVelocityBlender
            | ResType::YSpeedBlender
            | ResType::ZEx00ExposureBlender => Ok(Element::Blender(value.try_into()?)),
            ResType::AbsTemperatureSelector
            | ResType::ArmorSelector
            | ResType::ArrowSelector
            | ResType::AttentionSelector
            | ResType::BoolSelector
            | ResType::ButtonSelector
            | ResType::ChargeSelector
            | ResType::ComboSelector
            | ResType::DiffAngleYSelector
            | ResType::DirectionAngleSelector
            | ResType::DistanceSelector
            | ResType::DungeonClearSelector
            | ResType::DungeonNumberSelector
            | ResType::EmotionSelector
            | ResType::EventFlagSelector
            | ResType::EyeSelector
            | ResType::EyebrowSelector
            | ResType::FaceEmotionSelector
            | ResType::FootBLLifeSelector
            | ResType::FootBRLifeSelector
            | ResType::FootFLLifeSelector
            | ResType::FootFRLifeSelector
            | ResType::ForwardBentSelector
            | ResType::GearSelector
            | ResType::GenerationSelector
            | ResType::GrabTypeSelector
            | ResType::GroundNormalSelector
            | ResType::GroundNormalSideSelector
            | ResType::MaskSelector
            | ResType::MouthSelector
            | ResType::NoLoopStickAngleSelector
            | ResType::NodePosSelector
            | ResType::PersonalitySelector
            | ResType::PostureSelector
            | ResType::PreASSelector
            | ResType::PreExclusionRandomSelector
            | ResType::RandomSelector
            | ResType::RideSelector
            | ResType::RightStickAngleSelector
            | ResType::RightStickValueSelector
            | ResType::RightStickXSelector
            | ResType::RightStickYSelector
            | ResType::SelfHeightSelector
            | ResType::SelfWeightSelector
            | ResType::SizeSelector
            | ResType::SpeedSelector
            | ResType::StickAngleSelector
            | ResType::StickValueSelector
            | ResType::StickXSelector
            | ResType::StickYSelector
            | ResType::StressSelector
            | ResType::TemperatureSelector
            | ResType::TimeSelector
            | ResType::TiredSelector
            | ResType::UseItemSelector
            | ResType::UserAngle2Selector
            | ResType::UserAngleSelector
            | ResType::UserSpeedSelector
            | ResType::VariationSelector
            | ResType::WallAngleSelector
            | ResType::WeaponDetailSelector
            | ResType::WeaponSelector
            | ResType::WeatherSelector
            | ResType::WeightSelector
            | ResType::YSpeedSelector
            | ResType::ZEx00ExposureSelector => Ok(Element::Selector(value.try_into()?)),
            ResType::BoneVisibilityAsset
            | ResType::MatVisibilityAsset
            | ResType::ShaderParamAsset
            | ResType::ShaderParamColorAsset
            | ResType::ShaderParamTexSRTAsset
            | ResType::TexturePatternAsset => Ok(Element::AssetEx(value.try_into()?)),
            ResType::ClearMatAnmAsset | ResType::NoAnmAsset => {
                Ok(Element::Resource(value.try_into()?))
            }
            ResType::SequencePlayContainer => Ok(Element::SequencePlayContainer(value.try_into()?)),
            ResType::SkeletalAsset => Ok(Element::SkeletalAsset(value.try_into()?)),
            ResType::SyncPlayContainer => Ok(Element::ResourceWithChildren(value.try_into()?)),
            ResType::Invalid => {
                Err(UKError::Any(anyhow!(
                    "Bas file has invalid Element (TypeIndex: {})",
                    type_index
                )))
            }
        }
    }
}

impl From<Element> for ParameterList {
    fn from(value: Element) -> Self {
        match value {
            Element::Resource(e) => e.into(),
            Element::ResourceWithChildren(e) => e.into(),
            Element::SequencePlayContainer(e) => e.into(),
            Element::Selector(e) => e.into(),
            Element::Blender(e) => e.into(),
            Element::AssetEx(e) => e.into(),
            Element::SkeletalAsset(e) => e.into(),
        }
    }
}

impl Element {
    pub fn children(&self) -> Box<dyn Iterator<Item = &i32> + '_> {
        match self {
            Element::Selector(e) => e.children(),
            Element::Blender(e) => e.children(),
            Element::SequencePlayContainer(e) => e.children(),
            Element::Resource(_) => Box::new(std::iter::empty::<&i32>()),
            Element::ResourceWithChildren(e) => Box::new(e.children.values()),
            Element::AssetEx(_) => Box::new(std::iter::empty::<&i32>()),
            Element::SkeletalAsset(_) => Box::new(std::iter::empty::<&i32>()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Extension {
    FrameCtrl(FrameCtrl),
    TriggerEvents(TriggerEvents),
    HoldEvents(HoldEvents),
    StringArray(StringArray),
    Ranges(Ranges),
    FloatArray(FloatArray),
    IntArray(IntArray),
    BitIndex(BitIndex),
    BlenderBone(BlenderBone),
}

impl TryFrom<(&Name, &ParameterList)> for Extension {
    type Error = UKError;

    fn try_from(value: (&Name, &ParameterList)) -> Result<Self> {
        let (n, l) = value;
        match n.hash() {
            4007221886 => {
                Ok(Extension::FrameCtrl(
                    l.try_into().context("Extension has invalid FrameCtrl")?,
                ))
            }
            679723989 => {
                Ok(Extension::TriggerEvents(
                    l.try_into()
                        .context("Extension has invalid TriggerEvents")?,
                ))
            }
            4033433482 => {
                Ok(Extension::HoldEvents(
                    l.try_into().context("Extension has invalid HoldEvents")?,
                ))
            }
            203374876 => {
                Ok(Extension::StringArray(
                    l.try_into().context("Extension has invalid StringArray")?,
                ))
            }
            322024531 => {
                Ok(Extension::Ranges(
                    l.try_into().context("Extension has invalid Ranges")?,
                ))
            }
            3627016478 => {
                Ok(Extension::FloatArray(
                    l.try_into().context("Extension has invalid FloatArray")?,
                ))
            }
            3190114414 => {
                Ok(Extension::IntArray(
                    l.try_into().context("Extension has invalid IntArray")?,
                ))
            }
            127394560 => {
                Ok(Extension::BitIndex(
                    l.try_into().context("Extension has invalid BitIndex")?,
                ))
            }
            3977185723 => {
                Ok(Extension::BlenderBone(
                    l.try_into().context("Extension has invalid BlenderBone")?,
                ))
            }
            _ => {
                Err(UKError::Any(anyhow!(
                    "Extension has invalid key: {}, hash: {}",
                    n,
                    n.hash()
                )))
            }
        }
    }
}

impl From<Extension> for (&str, ParameterList) {
    fn from(value: Extension) -> Self {
        match value {
            Extension::FrameCtrl(e) => ("FrameCtrl", e.into()),
            Extension::TriggerEvents(e) => ("TriggerEvents", e.into()),
            Extension::HoldEvents(e) => ("HoldEvents", e.into()),
            Extension::StringArray(e) => ("StringArray", e.into()),
            Extension::Ranges(e) => ("Ranges", e.into()),
            Extension::FloatArray(e) => ("FloatArray", e.into()),
            Extension::IntArray(e) => ("IntArray", e.into()),
            Extension::BitIndex(e) => ("BitIndex", e.into()),
            Extension::BlenderBone(e) => ("BlenderBone", e.into()),
        }
    }
}

impl Mergeable for Extension {
    fn diff(&self, other: &Self) -> Self {
        match (self, other) {
            (Extension::FrameCtrl(a), Extension::FrameCtrl(b)) => Extension::FrameCtrl(a.diff(b)),
            (Extension::TriggerEvents(a), Extension::TriggerEvents(b)) => {
                Extension::TriggerEvents(a.diff(b))
            }
            (Extension::HoldEvents(a), Extension::HoldEvents(b)) => {
                Extension::HoldEvents(a.diff(b))
            }
            (Extension::StringArray(a), Extension::StringArray(b)) => {
                Extension::StringArray(a.diff(b))
            }
            (Extension::Ranges(a), Extension::Ranges(b)) => Extension::Ranges(a.diff(b)),
            (Extension::FloatArray(a), Extension::FloatArray(b)) => {
                Extension::FloatArray(a.diff(b))
            }
            (Extension::IntArray(a), Extension::IntArray(b)) => Extension::IntArray(a.diff(b)),
            (Extension::BitIndex(a), Extension::BitIndex(b)) => Extension::BitIndex(a.diff(b)),
            (Extension::BlenderBone(a), Extension::BlenderBone(b)) => {
                Extension::BlenderBone(a.diff(b))
            }
            _ => panic!("Attempted to diff invalid Extensions!"),
        }
    }

    fn merge(&self, diff: &Self) -> Self {
        match (self, diff) {
            (Extension::FrameCtrl(a), Extension::FrameCtrl(b)) => Extension::FrameCtrl(a.merge(b)),
            (Extension::TriggerEvents(a), Extension::TriggerEvents(b)) => {
                Extension::TriggerEvents(a.merge(b))
            }
            (Extension::HoldEvents(a), Extension::HoldEvents(b)) => {
                Extension::HoldEvents(a.merge(b))
            }
            (Extension::StringArray(a), Extension::StringArray(b)) => {
                Extension::StringArray(a.merge(b))
            }
            (Extension::Ranges(a), Extension::Ranges(b)) => Extension::Ranges(a.merge(b)),
            (Extension::FloatArray(a), Extension::FloatArray(b)) => {
                Extension::FloatArray(a.merge(b))
            }
            (Extension::IntArray(a), Extension::IntArray(b)) => Extension::IntArray(a.merge(b)),
            (Extension::BitIndex(a), Extension::BitIndex(b)) => Extension::BitIndex(a.merge(b)),
            (Extension::BlenderBone(a), Extension::BlenderBone(b)) => {
                Extension::BlenderBone(a.merge(b))
            }
            _ => panic!("Attempted to merge invalid Extensions!"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use roead::{aamp::Parameter, objs, params};

    use super::*;

    /// Some mod tools write `TypeIndex` as `U32` even though the game data
    /// uses signed `Int`. Both encodings must parse, and re-serializing must
    /// normalize back to a signed `Int`.
    #[test]
    fn unsigned_type_index_is_accepted_and_normalized() {
        let element = ParameterList {
            objects: objs!(
                "Parameters" => params!(
                    "TypeIndex" => Parameter::U32(10)
                )
            ),
            lists:   Default::default(),
        };

        let parsed = Element::try_from(&element).expect("a U32 TypeIndex must parse");
        assert!(matches!(parsed, Element::Resource(_)));

        let normalized: ParameterList = parsed.into();
        let type_index = normalized
            .objects
            .get("Parameters")
            .and_then(|parameters| parameters.get("TypeIndex"))
            .expect("TypeIndex round-trips");
        assert_eq!(type_index.as_i32().unwrap(), 10);
    }
}
