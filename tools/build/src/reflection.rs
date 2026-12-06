//! Reflection knowledge for offline builds: starts from `rbx_reflection_database::get()`, overlays an optional
//! `--api` file exported from Studio (`forge build api`), and builds a `forge_sync::schema::Schema` so the layout
//! reader parses every saved property and twin identically to `forge sync`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use forge_sync::schema::{Class as SchemaClass, Schema};
use forge_sync::value::ValueType;
use rbx_reflection::{
    DataType, PropertyDescriptor, PropertyKind, PropertySerialization, ReflectionDatabase,
};
use rbx_types::VariantType;
use serde::{Deserialize, Serialize};

/// Default file name written by `forge build api` and picked up automatically when present.
pub const DEFAULT_API_FILE: &str = ".forge-api.json";

/// Studio-exported reflection snapshot produced by `forge build api`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiOverlay {
    #[serde(default)]
    pub classes: BTreeMap<String, OverlayClass>,
    #[serde(default)]
    pub enums: BTreeMap<String, BTreeMap<String, u32>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OverlayClass {
    #[serde(default)]
    pub superclass: Option<String>,
    #[serde(default)]
    pub properties: BTreeMap<String, OverlayProp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayProp {
    pub engine: String,
    #[serde(rename = "enum", default)]
    pub enum_name: Option<String>,
}

/// Property resolution metadata for converting a parsed disk `Value` to an `rbx_types::Variant`.
#[derive(Debug, Clone)]
pub struct PropSpec {
    /// Property key stored in `WeakDom` (resolved alias target when applicable).
    pub target_name: String,
    pub value_type: ValueType,
    pub variant_type: VariantType,
    pub enum_name: Option<String>,
}

pub struct Reflection {
    db: &'static ReflectionDatabase<'static>,
    overlay: Option<ApiOverlay>,
    schema: Schema,
}

impl Reflection {
    /// Loads the base reflection database plus optional `api_path` (or `<repo>/.forge-api.json` when present).
    pub fn load(repo_root: &Path, api_path: Option<&Path>) -> Result<Self> {
        let db = rbx_reflection_database::get()
            .context("loading bundled/local rbx_reflection_database")?;
        let overlay = match api_path {
            Some(p) => Some(read_overlay(p)?),
            None => {
                let default_path = repo_root.join(DEFAULT_API_FILE);
                if default_path.is_file() {
                    Some(read_overlay(&default_path)?)
                } else {
                    None
                }
            }
        };
        let schema = build_schema(db, overlay.as_ref());
        Ok(Self {
            db,
            overlay,
            schema,
        })
    }

    /// Loads with only the base reflection database (for unit tests without files).
    pub fn base() -> Result<Self> {
        let db = rbx_reflection_database::get()
            .context("loading bundled/local rbx_reflection_database")?;
        let schema = build_schema(db, None);
        Ok(Self {
            db,
            overlay: None,
            schema,
        })
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.db.classes.contains_key(class)
            || self
                .overlay
                .as_ref()
                .is_some_and(|o| o.classes.contains_key(class))
    }

    /// Looks up a property on `class` or its superclasses, resolving aliases so the serialized type matches what
    /// `rbx_binary` and `rbx_xml` write.
    pub fn property_spec(&self, class: &str, property: &str) -> Option<PropSpec> {
        // Method readers in `forge sync` that map cleanly onto serialized properties in rbx-dom.
        if property == "ScaleFactor" && self.is_a(class, "Model") {
            return Some(PropSpec {
                target_name: "Scale".into(),
                value_type: ValueType::Float,
                variant_type: VariantType::Float32,
                enum_name: None,
            });
        }
        // Studio-synced `MaterialVariant` is a string name (`MaterialVariantSerialized`).
        if property == "MaterialVariant" && self.is_a(class, "BasePart") {
            return Some(PropSpec {
                target_name: "MaterialVariantSerialized".into(),
                value_type: ValueType::String,
                variant_type: VariantType::String,
                enum_name: None,
            });
        }

        // Check overlay first for newer properties not yet in `rbx_reflection_database`.
        if let Some(overlay) = &self.overlay
            && let Some(spec) = self.overlay_property_spec(overlay, class, property)
        {
            return Some(spec);
        }

        let desc = self.db.classes.get(class)?;
        for c in self.db.superclasses_iter(desc) {
            let Some(prop) = c.properties.get(property) else {
                continue;
            };
            if let Some(spec) = spec_from_descriptor(c, prop) {
                return Some(spec);
            }
        }
        None
    }

    /// Looks up the numeric value for `enum_name.item`, checking overlay enums before the bundled database.
    pub fn enum_value(&self, enum_name: &str, item: &str) -> Option<u32> {
        if let Some(overlay) = &self.overlay
            && let Some(val) = overlay.enums.get(enum_name).and_then(|e| e.get(item))
        {
            return Some(*val);
        }
        self.db
            .enums
            .get(enum_name)
            .and_then(|e| e.items.get(item))
            .copied()
    }

    pub fn is_a(&self, class: &str, ancestor: &str) -> bool {
        let mut current = Some(class);
        for _ in 0..64 {
            let Some(name) = current else {
                return false;
            };
            if name == ancestor {
                return true;
            }
            current = self.superclass_of(name);
        }
        false
    }

    fn superclass_of(&self, class: &str) -> Option<&str> {
        if let Some(overlay) = &self.overlay
            && let Some(c) = overlay.classes.get(class)
            && let Some(s) = c.superclass.as_deref()
        {
            return Some(s);
        }
        self.db.classes.get(class).and_then(|c| c.superclass)
    }

    fn overlay_property_spec(
        &self,
        overlay: &ApiOverlay,
        class: &str,
        property: &str,
    ) -> Option<PropSpec> {
        let mut current = Some(class);
        for _ in 0..64 {
            let name = current?;
            if let Some(c) = overlay.classes.get(name)
                && let Some(p) = c.properties.get(property)
                && let Some((value_type, variant_type)) = map_engine_type(&p.engine)
            {
                return Some(PropSpec {
                    target_name: property.to_string(),
                    value_type,
                    variant_type,
                    enum_name: p.enum_name.clone(),
                });
            }
            current = self.superclass_of(name);
        }
        None
    }
}

fn read_overlay(path: &Path) -> Result<ApiOverlay> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("can't read API file {}", path.display()))?;
    serde_json::from_str(&text)
        .with_context(|| format!("{} isn't valid forge API JSON", path.display()))
}

fn spec_from_descriptor<'a>(
    owner: &rbx_reflection::ClassDescriptor<'a>,
    prop: &PropertyDescriptor<'a>,
) -> Option<PropSpec> {
    let canonical = match &prop.kind {
        PropertyKind::Canonical { .. } => prop,
        PropertyKind::Alias { alias_for } => owner.properties.get(*alias_for)?,
        _ => prop,
    };
    let effective = match &canonical.kind {
        PropertyKind::Canonical {
            serialization: PropertySerialization::SerializesAs(serialized_name),
        } => owner.properties.get(*serialized_name).unwrap_or(canonical),
        _ => canonical,
    };

    let (value_type, enum_name) = match &effective.data_type {
        DataType::Value(vt) => (map_variant_type(*vt)?, None),
        DataType::Enum(name) => (ValueType::Enum, Some((*name).to_string())),
        _ => return None,
    };
    Some(PropSpec {
        target_name: effective.name.to_string(),
        value_type,
        variant_type: effective.data_type.ty(),
        enum_name,
    })
}

fn build_schema(db: &ReflectionDatabase<'_>, overlay: Option<&ApiOverlay>) -> Schema {
    let mut classes: BTreeMap<String, SchemaClass> = BTreeMap::new();

    for (name, desc) in &db.classes {
        let mut props = BTreeMap::new();
        for (prop_name, prop_desc) in &desc.properties {
            if let Some(vt) = map_data_type(&prop_desc.data_type) {
                props.insert((*prop_name).to_string(), vt);
            }
        }
        classes.insert(
            (*name).to_string(),
            SchemaClass {
                superclass: desc.superclass.map(str::to_string),
                properties: props,
            },
        );
    }

    if let Some(overlay) = overlay {
        for (name, desc) in &overlay.classes {
            let entry = classes.entry(name.clone()).or_insert_with(|| SchemaClass {
                superclass: desc.superclass.clone(),
                properties: BTreeMap::new(),
            });
            if entry.superclass.is_none() {
                entry.superclass = desc.superclass.clone();
            }
            for (prop_name, prop_desc) in &desc.properties {
                if let Some((vt, _)) = map_engine_type(&prop_desc.engine) {
                    entry.properties.insert(prop_name.clone(), vt);
                }
            }
        }
    }

    // Ensure `forge sync` twins & method readers always exist in the schema.
    let extra = [
        ("Instance", "Name", ValueType::String),
        ("LuaSourceContainer", "Source", ValueType::String),
        ("BasePart", "Color", ValueType::Color3),
        ("BasePart", "Size", ValueType::Vector3),
        ("BasePart", "MaterialVariant", ValueType::String),
        ("Part", "Shape", ValueType::Enum),
        ("Model", "WorldPivot", ValueType::CFrame),
        ("Model", "ScaleFactor", ValueType::Float),
        ("Humanoid", "Health", ValueType::Float),
        ("WeldConstraint", "Part0", ValueType::Ref),
        ("WeldConstraint", "Part1", ValueType::Ref),
    ];
    for (cls, prop, vt) in extra {
        if let Some(entry) = classes.get_mut(cls) {
            entry.properties.entry(prop.to_string()).or_insert(vt);
        }
    }

    Schema { classes }
}

fn map_data_type(dt: &DataType<'_>) -> Option<ValueType> {
    match dt {
        DataType::Value(vt) => map_variant_type(*vt),
        DataType::Enum(_) => Some(ValueType::Enum),
        _ => None,
    }
}

pub fn map_variant_type(vt: VariantType) -> Option<ValueType> {
    Some(match vt {
        VariantType::Bool => ValueType::Bool,
        VariantType::Int32 | VariantType::Int64 => ValueType::Int,
        VariantType::Float32 | VariantType::Float64 => ValueType::Float,
        VariantType::String | VariantType::ContentId => ValueType::String,
        VariantType::Content => ValueType::Content,
        VariantType::Enum | VariantType::EnumItem => ValueType::Enum,
        VariantType::BrickColor => ValueType::BrickColor,
        VariantType::Color3 | VariantType::Color3uint8 => ValueType::Color3,
        VariantType::ColorSequence => ValueType::ColorSequence,
        VariantType::NumberSequence => ValueType::NumberSequence,
        VariantType::NumberRange => ValueType::NumberRange,
        VariantType::CFrame | VariantType::OptionalCFrame => ValueType::CFrame,
        VariantType::Faces => ValueType::Faces,
        VariantType::Axes => ValueType::Axes,
        VariantType::Font => ValueType::Font,
        VariantType::PhysicalProperties => ValueType::PhysicalProperties,
        VariantType::Ray => ValueType::Ray,
        VariantType::Rect => ValueType::Rect,
        VariantType::Ref => ValueType::Ref,
        VariantType::SecurityCapabilities => ValueType::SecurityCapabilities,
        VariantType::UDim => ValueType::UDim,
        VariantType::UDim2 => ValueType::UDim2,
        VariantType::Vector2 => ValueType::Vector2,
        VariantType::Vector3 => ValueType::Vector3,
        VariantType::Vector3int16 => ValueType::Vector3int16,
        _ => return None,
    })
}

fn map_engine_type(engine: &str) -> Option<(ValueType, VariantType)> {
    Some(match engine {
        "bool" => (ValueType::Bool, VariantType::Bool),
        "int" => (ValueType::Int, VariantType::Int32),
        "int64" => (ValueType::Int, VariantType::Int64),
        "float" => (ValueType::Float, VariantType::Float32),
        "double" => (ValueType::Float, VariantType::Float64),
        "string" => (ValueType::String, VariantType::String),
        "ContentId" => (ValueType::String, VariantType::ContentId),
        "Content" => (ValueType::Content, VariantType::Content),
        "Enum" => (ValueType::Enum, VariantType::Enum),
        "BrickColor" => (ValueType::BrickColor, VariantType::BrickColor),
        "Color3" => (ValueType::Color3, VariantType::Color3),
        "ColorSequence" => (ValueType::ColorSequence, VariantType::ColorSequence),
        "NumberSequence" => (ValueType::NumberSequence, VariantType::NumberSequence),
        "NumberRange" => (ValueType::NumberRange, VariantType::NumberRange),
        "CoordinateFrame" => (ValueType::CFrame, VariantType::CFrame),
        "OptionalCoordinateFrame" => (ValueType::CFrame, VariantType::OptionalCFrame),
        "Faces" => (ValueType::Faces, VariantType::Faces),
        "Axes" => (ValueType::Axes, VariantType::Axes),
        "Font" => (ValueType::Font, VariantType::Font),
        "PhysicalProperties" => (
            ValueType::PhysicalProperties,
            VariantType::PhysicalProperties,
        ),
        "Ray" => (ValueType::Ray, VariantType::Ray),
        "Rect2D" => (ValueType::Rect, VariantType::Rect),
        "RefType" => (ValueType::Ref, VariantType::Ref),
        "SecurityCapabilities" => (
            ValueType::SecurityCapabilities,
            VariantType::SecurityCapabilities,
        ),
        "UDim" => (ValueType::UDim, VariantType::UDim),
        "UDim2" => (ValueType::UDim2, VariantType::UDim2),
        "Vector2" => (ValueType::Vector2, VariantType::Vector2),
        "Vector3" => (ValueType::Vector3, VariantType::Vector3),
        "Vector3int16" => (ValueType::Vector3int16, VariantType::Vector3int16),
        _ => return None,
    })
}

pub fn serialize_overlay_error(e: &anyhow::Error) -> anyhow::Error {
    anyhow!("{e:#}")
}
