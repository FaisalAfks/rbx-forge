//! Turns synced trees (`Kind::Service`, `Kind::Synced`, `Kind::Packages`) on disk into an `rbx_dom_weak::WeakDom`
//! and writes binary (`.rbxl`, `.rbxm`) or XML (`.rbxlx`, `.rbxmx`) files without Studio (decision 0017).

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use forge_core::game::Game as CoreGame;
use forge_sync::commands::{disk_tree, missing};
use forge_sync::tree::Node;
use forge_sync::trees::{self, Kind, Tree};
use forge_sync::value::{Physical, RefTarget, Value};
use rbx_dom_weak::types::{
    Attributes, Axes, BrickColor, CFrame, Color3, Color3uint8, ColorSequence,
    ColorSequenceKeypoint, Content, ContentId, CustomPhysicalProperties, Enum, EnumItem, Faces,
    Font, FontStyle, FontWeight, Matrix3, NumberRange, NumberSequence, NumberSequenceKeypoint,
    PhysicalProperties, Ray, Rect, Ref, SecurityCapabilities, Tags, UDim, UDim2, Variant,
    VariantType, Vector2, Vector3, Vector3int16,
};
use rbx_dom_weak::{InstanceBuilder, WeakDom};

use crate::reflection::Reflection;

/// Built-in Roblox child containers under services whose class matches their name.
const CONTAINERS: [(&str, &str); 2] = [
    ("StarterPlayer", "StarterPlayerScripts"),
    ("StarterPlayer", "StarterCharacterScripts"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Rbxl,
    Rbxlx,
    Rbxm,
    Rbxmx,
}

impl OutputFormat {
    pub fn from_path(path: &Path) -> Result<Self> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "rbxl" => Ok(Self::Rbxl),
            "rbxlx" => Ok(Self::Rbxlx),
            "rbxm" => Ok(Self::Rbxm),
            "rbxmx" => Ok(Self::Rbxmx),
            _ => bail!(
                "{}: unknown output extension (expected .rbxl, .rbxlx, .rbxm, or .rbxmx)",
                path.display()
            ),
        }
    }

    pub fn is_model(self) -> bool {
        matches!(self, Self::Rbxm | Self::Rbxmx)
    }
}

pub struct BuildOptions<'a> {
    pub place: Option<&'a str>,
    pub tree: Option<&'a str>,
    pub api: Option<&'a Path>,
    pub format: OutputFormat,
}

pub struct BuiltPlace {
    pub dom: WeakDom,
    /// Top-level refs to serialize (`dom.root().children()` for places, single tree root for models).
    pub roots: Vec<Ref>,
    pub tree_count: usize,
    pub instance_count: usize,
}

struct PendingRef {
    owner: Ref,
    tree_index: usize,
    path_label: String,
    property: String,
    target: RefTarget,
}

/// Builds a place or model file into memory from `game`.
pub fn build_bytes(core_game: &CoreGame, opts: &BuildOptions<'_>) -> Result<(Vec<u8>, BuiltPlace)> {
    let built = build_dom(core_game, opts)?;
    let mut out = Vec::new();
    match opts.format {
        OutputFormat::Rbxl | OutputFormat::Rbxm => {
            rbx_binary::to_writer(&mut out, &built.dom, &built.roots)
                .context("writing Roblox binary file")?;
        }
        OutputFormat::Rbxlx | OutputFormat::Rbxmx => {
            rbx_xml::to_writer_default(&mut out, &built.dom, &built.roots)
                .context("writing Roblox XML file")?;
        }
    }
    Ok((out, built))
}

/// Reads all selected trees on disk, validates against reflection, resolves references, and returns the `WeakDom`.
pub fn build_dom(core_game: &CoreGame, opts: &BuildOptions<'_>) -> Result<BuiltPlace> {
    let reflection = Reflection::load(&core_game.root, opts.api)?;
    let game = trees::read(core_game)?;
    let (place_name, _) = game.resolve_place(opts.place)?;
    let mut selected: Vec<Tree> = game.trees_for(place_name);

    if let Some(filter) = opts.tree {
        let norm = filter.replace('\\', "/");
        selected.retain(|t| {
            t.studio.join(".") == filter || t.disk.to_string_lossy().replace('\\', "/") == norm
        });
        if selected.is_empty() {
            bail!(
                "no synced tree matches {filter:?} in {}",
                forge_core::game::FILE_NAME
            );
        }
    }
    if opts.format.is_model() {
        if selected.is_empty() {
            bail!("nothing to build as a model: no matching trees");
        }
        if selected.len() > 1 {
            bail!(
                "building a .rbxm/.rbxmx model needs one tree: pass --tree <studio-path> ({} trees matched)",
                selected.len()
            );
        }
        if selected[0].kind == Kind::Service {
            bail!("a kind = \"service\" entry builds into a place (.rbxl/.rbxlx), not a model");
        }
    }

    let mut nodes: Vec<(Tree, Node)> = Vec::with_capacity(selected.len());
    for tree in selected {
        let folder = game.root.join(&tree.disk);
        if let Some(why) = missing(tree.kind, &folder) {
            bail!("{}: {why}", tree.disk.display());
        }
        let top_name = tree.studio.last().expect("checked in trees::read");
        let node = disk_tree(
            tree.kind,
            top_name,
            &folder,
            &tree.ignore,
            reflection.schema(),
        )
        .with_context(|| format!("reading {}", tree.studio.join(".")))?;
        nodes.push((tree, node));
    }

    build_from_trees(&nodes, &reflection, opts.format.is_model())
}

/// Lower-level builder from already-parsed `(Tree, Node)` pairs, shared with unit tests.
pub fn build_from_trees(
    trees: &[(Tree, Node)],
    reflection: &Reflection,
    as_model: bool,
) -> Result<BuiltPlace> {
    let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
    let dm_ref = dom.root_ref();
    let mut by_id: HashMap<(usize, u32), Ref> = HashMap::new();
    let mut by_path: BTreeMap<Vec<String>, Ref> = BTreeMap::new();
    let mut pending_refs: Vec<PendingRef> = Vec::new();
    let mut instances = 0usize;

    let mut model_roots = Vec::new();
    for (tree_index, (tree, node)) in trees.iter().enumerate() {
        let mut ctx = MountCtx {
            dom: &mut dom,
            reflection,
            tree_index,
            by_id: &mut by_id,
            by_path: &mut by_path,
            pending_refs: &mut pending_refs,
            instances: &mut instances,
        };
        if as_model {
            let root_ref = ctx.insert_subtree(dm_ref, &[], node, tree.studio.last())?;
            model_roots.push(root_ref);
        } else if tree.kind == Kind::Service {
            let svc_name = &tree.studio[0];
            let svc_ref = ensure_service(ctx.dom, ctx.by_path, svc_name);
            ctx.apply_node_body(svc_ref, std::slice::from_ref(svc_name), node, true)?;
        } else {
            let (last, parents) = tree.studio.split_last().expect("checked in trees::read");
            let mut parent_ref = dm_ref;
            let mut cur_path: Vec<String> = Vec::new();
            for (depth, seg) in parents.iter().enumerate() {
                let class = if depth == 0
                    || CONTAINERS.contains(&(cur_path[depth - 1].as_str(), seg.as_str()))
                {
                    seg.as_str()
                } else {
                    "Folder"
                };
                cur_path.push(seg.clone());
                parent_ref = ensure_child(ctx.dom, ctx.by_path, parent_ref, &cur_path, seg, class);
            }
            ctx.insert_subtree(parent_ref, &cur_path, node, Some(last))?;
        }
    }

    for pending in pending_refs {
        let resolved = match &pending.target {
            RefTarget::Node(id) => {
                by_id
                    .get(&(pending.tree_index, *id))
                    .copied()
                    .ok_or_else(|| {
                        anyhow!(
                            "{}.{}: internal reference target id {id} doesn't exist in tree",
                            pending.path_label,
                            pending.property
                        )
                    })?
            }
            RefTarget::Outside(path) => by_path.get(path).copied().ok_or_else(|| {
                anyhow!(
                    "{}.{}: reference target {} isn't in the built place",
                    pending.path_label,
                    pending.property,
                    path.join(".")
                )
            })?,
            RefTarget::Path(raw) => {
                bail!(
                    "{}.{}: unresolved reference path {raw:?}",
                    pending.path_label,
                    pending.property
                );
            }
        };
        let inst = dom
            .get_by_ref_mut(pending.owner)
            .expect("owner ref exists in dom");
        inst.properties
            .insert(pending.property.into(), Variant::Ref(resolved));
    }

    let roots = if as_model {
        model_roots
    } else {
        dom.root().children().to_vec()
    };

    Ok(BuiltPlace {
        dom,
        roots,
        tree_count: trees.len(),
        instance_count: instances,
    })
}

struct MountCtx<'a> {
    dom: &'a mut WeakDom,
    reflection: &'a Reflection,
    tree_index: usize,
    by_id: &'a mut HashMap<(usize, u32), Ref>,
    by_path: &'a mut BTreeMap<Vec<String>, Ref>,
    pending_refs: &'a mut Vec<PendingRef>,
    instances: &'a mut usize,
}

impl MountCtx<'_> {
    fn insert_subtree(
        &mut self,
        parent: Ref,
        parent_path: &[String],
        node: &Node,
        override_name: Option<&String>,
    ) -> Result<Ref> {
        let name = override_name.unwrap_or(&node.name);
        if !self.reflection.has_class(&node.class) {
            bail!(
                "{}: unknown class {:?} (run `forge build api` if Studio added it)",
                path_str(parent_path, name),
                node.class
            );
        }

        let mut builder = InstanceBuilder::new(&node.class).with_name(name);
        if let Some(model_bytes) = &node.model {
            apply_model_properties(&mut builder, model_bytes).with_context(|| {
                format!("reading embedded model for {}", path_str(parent_path, name))
            })?;
        }

        let inst_ref = self.dom.insert(parent, builder);
        *self.instances += 1;

        let mut cur_path = parent_path.to_vec();
        cur_path.push(name.clone());
        self.by_id.insert((self.tree_index, node.id), inst_ref);
        self.by_path.entry(cur_path.clone()).or_insert(inst_ref);

        self.apply_node_body(inst_ref, &cur_path, node, false)?;

        for child in &node.children {
            self.insert_subtree(inst_ref, &cur_path, child, None)?;
        }
        Ok(inst_ref)
    }

    fn apply_node_body(
        &mut self,
        inst_ref: Ref,
        cur_path: &[String],
        node: &Node,
        shallow_service: bool,
    ) -> Result<()> {
        let path_label = cur_path.join(".");
        if shallow_service && node.class != cur_path[0] {
            bail!(
                "{path_label}: service class {:?} doesn't match {:?}",
                node.class,
                cur_path[0]
            );
        }

        let mut props_to_set: Vec<(String, Variant)> = Vec::new();
        for (prop_name, value) in &node.properties {
            let Some(spec) = self.reflection.property_spec(&node.class, prop_name) else {
                bail!(
                    "{path_label}: class {:?} has no property {prop_name:?}",
                    node.class
                );
            };
            if let Value::Ref(target) = value {
                self.pending_refs.push(PendingRef {
                    owner: inst_ref,
                    tree_index: self.tree_index,
                    path_label: path_label.clone(),
                    property: spec.target_name,
                    target: target.clone(),
                });
                continue;
            }
            let variant = value_to_variant(
                value,
                spec.variant_type,
                spec.enum_name.as_deref(),
                self.reflection,
            )
            .map_err(|e| anyhow!("{path_label}.{prop_name}: {e:#}"))?;
            props_to_set.push((spec.target_name, variant));
        }

        if let Some(source) = &node.source {
            props_to_set.push(("Source".to_string(), Variant::String(source.clone())));
        }

        if !node.attributes.is_empty() {
            let mut attrs = Attributes::new();
            for (k, v) in &node.attributes {
                let variant = attribute_to_variant(v, self.reflection)
                    .with_context(|| format!("{path_label} attribute {k:?}"))?;
                attrs.insert(k.clone(), variant);
            }
            props_to_set.push(("Attributes".to_string(), Variant::Attributes(attrs)));
        }

        if !node.tags.is_empty() {
            props_to_set.push((
                "Tags".to_string(),
                Variant::Tags(Tags::from(node.tags.clone())),
            ));
        }

        let inst = self
            .dom
            .get_by_ref_mut(inst_ref)
            .expect("instance exists in dom");
        for (k, v) in props_to_set {
            inst.properties.insert(k.into(), v);
        }
        Ok(())
    }
}

fn ensure_service(dom: &mut WeakDom, by_path: &mut BTreeMap<Vec<String>, Ref>, name: &str) -> Ref {
    let key = vec![name.to_string()];
    if let Some(&r) = by_path.get(&key) {
        return r;
    }
    let dm = dom.root_ref();
    let r = dom.insert(dm, InstanceBuilder::new(name).with_name(name));
    by_path.insert(key, r);
    r
}

fn ensure_child(
    dom: &mut WeakDom,
    by_path: &mut BTreeMap<Vec<String>, Ref>,
    parent: Ref,
    path: &[String],
    name: &str,
    class: &str,
) -> Ref {
    let key = path.to_vec();
    if let Some(&r) = by_path.get(&key) {
        return r;
    }
    let r = dom.insert(parent, InstanceBuilder::new(class).with_name(name));
    by_path.insert(key, r);
    r
}

fn path_str(parent: &[String], name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{}.{name}", parent.join("."))
    }
}

/// Copies the serialized properties of a single-instance `.rbxm` (or `.rbxmx`) onto `builder`, skipping `Name` and
/// `Attributes`/`Tags` that the TOML layer overrides cleanly.
fn apply_model_properties(builder: &mut InstanceBuilder, bytes: &[u8]) -> Result<()> {
    let model_dom = match rbx_binary::from_reader(Cursor::new(bytes)) {
        Ok(d) => d,
        Err(_) => rbx_xml::from_reader_default(Cursor::new(bytes))
            .context("decoding model as binary .rbxm or XML .rbxmx")?,
    };
    let Some(&root_id) = model_dom.root().children().first() else {
        bail!("embedded model has no root instance");
    };
    let root = model_dom
        .get_by_ref(root_id)
        .expect("root child exists in decoded model");
    for (prop, value) in &root.properties {
        if prop == "Name" || matches!(value, Variant::Ref(_)) {
            continue;
        }
        builder.add_property(prop.as_str(), value.clone());
    }
    Ok(())
}

fn value_to_variant(
    value: &Value,
    expected: VariantType,
    enum_name: Option<&str>,
    reflection: &Reflection,
) -> Result<Variant> {
    Ok(match (value, expected) {
        (Value::Bool(b), _) => Variant::Bool(*b),
        (Value::Int(i), VariantType::Int64) => Variant::Int64(*i),
        (Value::Int(i), VariantType::Int32) => Variant::Int32(
            i32::try_from(*i).map_err(|_| anyhow!("int {i} doesn't fit in 32-bit integer"))?,
        ),
        (Value::Int(i), _) => Variant::Int64(*i),
        (Value::Float(f), VariantType::Float64) => Variant::Float64(*f),
        (Value::Float(f), VariantType::Float32) => Variant::Float32(*f as f32),
        (Value::Float(f), _) => Variant::Float32(*f as f32),
        (Value::String(s), VariantType::ContentId) => {
            Variant::ContentId(ContentId::from(s.clone()))
        }
        (Value::String(s), VariantType::Content) => Variant::Content(to_content(s)),
        (Value::String(s), _) => Variant::String(s.clone()),
        (Value::Content(s), VariantType::ContentId) => {
            Variant::ContentId(ContentId::from(s.clone()))
        }
        (Value::Content(s), _) => Variant::Content(to_content(s)),
        (Value::Enum(item), _) => {
            let enum_name =
                enum_name.ok_or_else(|| anyhow!("missing Enum name for item {item:?}"))?;
            let id = reflection
                .enum_value(enum_name, item)
                .ok_or_else(|| anyhow!("Enum.{enum_name} has no item {item:?}"))?;
            if expected == VariantType::EnumItem {
                Variant::EnumItem(EnumItem {
                    ty: enum_name.to_string(),
                    value: id,
                })
            } else {
                Variant::Enum(Enum::from_u32(id))
            }
        }
        (Value::BrickColor(n), _) => {
            let num =
                u16::try_from(*n).map_err(|_| anyhow!("BrickColor number {n} out of range"))?;
            let bc = BrickColor::from_number(num)
                .ok_or_else(|| anyhow!("unknown BrickColor number {n}"))?;
            Variant::BrickColor(bc)
        }
        (Value::Color3([r, g, b]), VariantType::Color3uint8) => {
            let c = Color3::new(*r as f32, *g as f32, *b as f32);
            Variant::Color3uint8(Color3uint8::from(c))
        }
        (Value::Color3([r, g, b]), _) => {
            Variant::Color3(Color3::new(*r as f32, *g as f32, *b as f32))
        }
        (Value::ColorSequence(keys), _) => Variant::ColorSequence(ColorSequence {
            keypoints: keys
                .iter()
                .map(|(t, [r, g, b])| {
                    ColorSequenceKeypoint::new(
                        *t as f32,
                        Color3::new(*r as f32, *g as f32, *b as f32),
                    )
                })
                .collect(),
        }),
        (Value::NumberSequence(keys), _) => Variant::NumberSequence(NumberSequence {
            keypoints: keys
                .iter()
                .map(|[t, v, e]| NumberSequenceKeypoint::new(*t as f32, *v as f32, *e as f32))
                .collect(),
        }),
        (Value::NumberRange([min, max]), _) => {
            Variant::NumberRange(NumberRange::new(*min as f32, *max as f32))
        }
        (Value::CFrame(m), expected_cf) => {
            let pos = Vector3::new(m[0] as f32, m[1] as f32, m[2] as f32);
            let ori = Matrix3::new(
                Vector3::new(m[3] as f32, m[4] as f32, m[5] as f32),
                Vector3::new(m[6] as f32, m[7] as f32, m[8] as f32),
                Vector3::new(m[9] as f32, m[10] as f32, m[11] as f32),
            );
            let cf = CFrame::new(pos, ori);
            if expected_cf == VariantType::OptionalCFrame {
                Variant::OptionalCFrame(Some(cf))
            } else {
                Variant::CFrame(cf)
            }
        }
        (Value::Faces(names), _) => {
            let mut bits = 0u8;
            for name in names {
                bits |= match name.as_str() {
                    "Right" => Faces::RIGHT.bits(),
                    "Top" => Faces::TOP.bits(),
                    "Back" => Faces::BACK.bits(),
                    "Left" => Faces::LEFT.bits(),
                    "Bottom" => Faces::BOTTOM.bits(),
                    "Front" => Faces::FRONT.bits(),
                    other => bail!("unknown Faces item {other:?}"),
                };
            }
            Variant::Faces(Faces::from_bits(bits).unwrap_or_else(Faces::empty))
        }
        (Value::Axes(names), _) => {
            let mut bits = 0u8;
            for name in names {
                bits |= match name.as_str() {
                    "X" => Axes::X.bits(),
                    "Y" => Axes::Y.bits(),
                    "Z" => Axes::Z.bits(),
                    other => bail!("unknown Axes item {other:?}"),
                };
            }
            Variant::Axes(Axes::from_bits(bits).unwrap_or_else(Axes::empty))
        }
        (
            Value::Font {
                family,
                weight,
                style,
            },
            _,
        ) => {
            let w = parse_font_weight(weight)?;
            let s = parse_font_style(style)?;
            Variant::Font(Font::new(family, w, s))
        }
        (Value::PhysicalProperties(p), _) => Variant::PhysicalProperties(to_physical(p)),
        (Value::Ray { origin, direction }, _) => Variant::Ray(Ray::new(
            Vector3::new(origin[0] as f32, origin[1] as f32, origin[2] as f32),
            Vector3::new(
                direction[0] as f32,
                direction[1] as f32,
                direction[2] as f32,
            ),
        )),
        (Value::Rect([x0, y0, x1, y1]), _) => Variant::Rect(Rect::new(
            Vector2::new(*x0 as f32, *y0 as f32),
            Vector2::new(*x1 as f32, *y1 as f32),
        )),
        (Value::SecurityCapabilities(names), _) => {
            let mut bits = 0u64;
            for name in names {
                let bit = reflection
                    .enum_value("SecurityCapability", name)
                    .ok_or_else(|| anyhow!("unknown SecurityCapability {name:?}"))?;
                if bit < 64 {
                    bits |= 1u64 << bit;
                }
            }
            Variant::SecurityCapabilities(SecurityCapabilities::from_bits(bits))
        }
        (Value::UDim(s, o), _) => Variant::UDim(UDim::new(*s as f32, *o as i32)),
        (Value::UDim2(xs, xo, ys, yo), _) => Variant::UDim2(UDim2::new(
            UDim::new(*xs as f32, *xo as i32),
            UDim::new(*ys as f32, *yo as i32),
        )),
        (Value::Vector2([x, y]), _) => Variant::Vector2(Vector2::new(*x as f32, *y as f32)),
        (Value::Vector3([x, y, z]), _) => {
            Variant::Vector3(Vector3::new(*x as f32, *y as f32, *z as f32))
        }
        (Value::Vector3int16([x, y, z]), _) => {
            Variant::Vector3int16(Vector3int16::new(*x as i16, *y as i16, *z as i16))
        }
        (Value::Ref(_), _) => bail!("Ref values must be resolved in pass 2"),
    })
}

fn attribute_to_variant(value: &Value, reflection: &Reflection) -> Result<Variant> {
    Ok(match value {
        Value::Bool(b) => Variant::Bool(*b),
        Value::Float(f) => Variant::Float64(*f),
        Value::Int(i) => Variant::Float64(*i as f64),
        Value::String(s) => Variant::String(s.clone()),
        Value::Enum(s) => {
            let (ty, item) = s
                .split_once('.')
                .ok_or_else(|| anyhow!("Enum attribute {s:?} must be \"EnumType.ItemName\""))?;
            let id = reflection
                .enum_value(ty, item)
                .ok_or_else(|| anyhow!("Enum.{ty} has no item {item:?}"))?;
            Variant::EnumItem(EnumItem {
                ty: ty.to_string(),
                value: id,
            })
        }
        other => value_to_variant(other, default_attr_variant_type(other), None, reflection)?,
    })
}

fn default_attr_variant_type(value: &Value) -> VariantType {
    match value {
        Value::Color3(_) => VariantType::Color3,
        Value::ColorSequence(_) => VariantType::ColorSequence,
        Value::NumberSequence(_) => VariantType::NumberSequence,
        Value::NumberRange(_) => VariantType::NumberRange,
        Value::Rect(_) => VariantType::Rect,
        Value::UDim(..) => VariantType::UDim,
        Value::UDim2(..) => VariantType::UDim2,
        Value::Vector2(_) => VariantType::Vector2,
        Value::Vector3(_) => VariantType::Vector3,
        Value::Font { .. } => VariantType::Font,
        Value::BrickColor(_) => VariantType::BrickColor,
        Value::CFrame(_) => VariantType::CFrame,
        _ => VariantType::String,
    }
}

fn to_content(s: &str) -> Content {
    if s.is_empty() {
        Content::none()
    } else {
        Content::from_uri(s)
    }
}

fn to_physical(p: &Physical) -> PhysicalProperties {
    PhysicalProperties::Custom(CustomPhysicalProperties::new(
        p.density as f32,
        p.friction as f32,
        p.elasticity as f32,
        p.friction_weight as f32,
        p.elasticity_weight as f32,
        p.acoustic_absorption.unwrap_or(0.0) as f32,
    ))
}

fn parse_font_weight(s: &str) -> Result<FontWeight> {
    Ok(match s {
        "Thin" => FontWeight::Thin,
        "ExtraLight" => FontWeight::ExtraLight,
        "Light" => FontWeight::Light,
        "Regular" => FontWeight::Regular,
        "Medium" => FontWeight::Medium,
        "SemiBold" => FontWeight::SemiBold,
        "Bold" => FontWeight::Bold,
        "ExtraBold" => FontWeight::ExtraBold,
        "Heavy" => FontWeight::Heavy,
        other => bail!("unknown FontWeight {other:?}"),
    })
}

fn parse_font_style(s: &str) -> Result<FontStyle> {
    Ok(match s {
        "Normal" => FontStyle::Normal,
        "Italic" => FontStyle::Italic,
        other => bail!("unknown FontStyle {other:?}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_sync::ignore::Ignore;
    use forge_sync::layout;
    use forge_sync::trees::Kind;
    use serde_json::json;

    fn prop<'a>(inst: &'a rbx_dom_weak::Instance, name: &str) -> Option<&'a Variant> {
        inst.properties
            .iter()
            .find(|(k, _)| k.as_str() == name)
            .map(|(_, v)| v)
    }

    #[test]
    fn builds_and_round_trips_binary_and_xml_places() {
        let reflection = Reflection::base().unwrap();
        let lighting = Node {
            id: 1,
            class: "Lighting".into(),
            name: "Lighting".into(),
            properties: [("ClockTime".into(), Value::Float(14.25))].into(),
            ..Default::default()
        };
        let mut part_props = BTreeMap::new();
        part_props.insert("Anchored".into(), Value::Bool(true));
        part_props.insert("Color".into(), Value::Color3([0.25, 0.5, 0.75]));
        part_props.insert("Size".into(), Value::Vector3([4.0, 2.0, 6.0]));
        part_props.insert("Shape".into(), Value::Enum("Cylinder".into()));
        part_props.insert(
            "CFrame".into(),
            Value::CFrame([1.0, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        );
        part_props.insert("Material".into(), Value::Enum("SmoothPlastic".into()));
        part_props.insert("MaterialVariant".into(), Value::String("BrickDark".into()));

        let mut script_props = BTreeMap::new();
        script_props.insert("Enabled".into(), Value::Bool(false));

        let mut weld_props = BTreeMap::new();
        weld_props.insert("Part0".into(), Value::Ref(RefTarget::Node(2)));
        weld_props.insert(
            "Part1".into(),
            Value::Ref(RefTarget::Outside(vec![
                "ReplicatedStorage".into(),
                "Shared".into(),
                "Target".into(),
            ])),
        );

        let world_model = Node {
            id: 1,
            class: "Folder".into(),
            name: "Arena".into(),
            attributes: [
                ("Round".into(), Value::Float(3.0)),
                ("Accent".into(), Value::Color3([1.0, 0.5, 0.0])),
            ]
            .into(),
            tags: vec!["Map".into()],
            children: vec![
                Node {
                    id: 2,
                    class: "Part".into(),
                    name: "Floor".into(),
                    properties: part_props,
                    children: vec![Node {
                        id: 3,
                        class: "WeldConstraint".into(),
                        name: "Weld".into(),
                        properties: weld_props,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Node {
                    id: 4,
                    class: "Script".into(),
                    name: "Runner".into(),
                    properties: script_props,
                    source: Some("print('hello')\n".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let shared_target = Node {
            id: 1,
            class: "Folder".into(),
            name: "Shared".into(),
            children: vec![Node {
                id: 2,
                class: "Part".into(),
                name: "Target".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let trees = vec![
            (
                Tree {
                    studio: vec!["Lighting".into()],
                    disk: "services/lighting".into(),
                    kind: Kind::Service,
                    ignore: Ignore::default(),
                    places: None,
                },
                lighting,
            ),
            (
                Tree {
                    studio: vec!["Workspace".into(), "Arena".into()],
                    disk: "maps/arena".into(),
                    kind: Kind::Synced,
                    ignore: Ignore::default(),
                    places: None,
                },
                world_model,
            ),
            (
                Tree {
                    studio: vec!["ReplicatedStorage".into(), "Shared".into()],
                    disk: "shared".into(),
                    kind: Kind::Synced,
                    ignore: Ignore::default(),
                    places: None,
                },
                shared_target,
            ),
        ];

        let built = build_from_trees(&trees, &reflection, false).unwrap();
        let mut binary = Vec::new();
        rbx_binary::to_writer(&mut binary, &built.dom, &built.roots).unwrap();
        let decoded = rbx_binary::from_reader(Cursor::new(&binary)).unwrap();

        let lighting_ref = *decoded
            .root()
            .children()
            .iter()
            .find(|&&r| decoded.get_by_ref(r).unwrap().name == "Lighting")
            .unwrap();
        assert_eq!(
            prop(decoded.get_by_ref(lighting_ref).unwrap(), "ClockTime"),
            Some(&Variant::Float32(14.25))
        );

        let ws_ref = *decoded
            .root()
            .children()
            .iter()
            .find(|&&r| decoded.get_by_ref(r).unwrap().name == "Workspace")
            .unwrap();
        let arena_ref = decoded.get_by_ref(ws_ref).unwrap().children()[0];
        let arena = decoded.get_by_ref(arena_ref).unwrap();
        assert!(prop(arena, "Attributes").is_some());
        assert!(prop(arena, "Tags").is_some());

        let mut xml = Vec::new();
        rbx_xml::to_writer_default(&mut xml, &built.dom, &built.roots).unwrap();
        let decoded_xml = rbx_xml::from_reader_default(Cursor::new(&xml)).unwrap();
        assert!(!decoded_xml.root().children().is_empty());
    }

    #[test]
    fn meshpart_model_overlays_toml_properties() {
        let reflection = Reflection::base().unwrap();
        let mut rbxm_dom = WeakDom::new(
            InstanceBuilder::new("MeshPart")
                .with_name("Crate")
                .with_property("MeshId", Variant::ContentId("rbxassetid://12345".into()))
                .with_property("Anchored", Variant::Bool(false)),
        );
        let root_ref = rbxm_dom.root_ref();
        let _ = &mut rbxm_dom;
        let mut rbxm_bytes = Vec::new();
        rbx_binary::to_writer(&mut rbxm_bytes, &rbxm_dom, &[root_ref]).unwrap();

        let node = Node {
            id: 1,
            class: "MeshPart".into(),
            name: "Crate".into(),
            properties: [("Anchored".into(), Value::Bool(true))].into(),
            model: Some(rbxm_bytes),
            ..Default::default()
        };
        let trees = vec![(
            Tree {
                studio: vec!["Workspace".into(), "Crate".into()],
                disk: "crate".into(),
                kind: Kind::Synced,
                ignore: Ignore::default(),
                places: None,
            },
            node,
        )];

        let built = build_from_trees(&trees, &reflection, true).unwrap();
        let inst = built.dom.get_by_ref(built.roots[0]).unwrap();
        assert_eq!(prop(inst, "Anchored"), Some(&Variant::Bool(true)));
        assert!(
            prop(inst, "MeshId").is_some() || prop(inst, "MeshContent").is_some(),
            "expected MeshId or MeshContent in {:?}",
            inst.properties
        );
    }

    #[test]
    fn rejects_unknown_class_property_and_enum_item() {
        let reflection = Reflection::base().unwrap();
        let bad_class = Node {
            id: 1,
            class: "NoSuchClass".into(),
            name: "Bad".into(),
            ..Default::default()
        };
        let tree = Tree {
            studio: vec!["Workspace".into(), "Bad".into()],
            disk: "bad".into(),
            kind: Kind::Synced,
            ignore: Ignore::default(),
            places: None,
        };
        let err = build_from_trees(&[(tree.clone(), bad_class)], &reflection, false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("NoSuchClass"), "{err}");

        let bad_prop = Node {
            id: 1,
            class: "Part".into(),
            name: "P".into(),
            properties: [("FakeProp".into(), Value::Bool(true))].into(),
            ..Default::default()
        };
        let err = build_from_trees(&[(tree.clone(), bad_prop)], &reflection, false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("FakeProp"), "{err}");

        let bad_enum = Node {
            id: 1,
            class: "Part".into(),
            name: "P".into(),
            properties: [("Material".into(), Value::Enum("NotAMaterial".into()))].into(),
            ..Default::default()
        };
        let err = build_from_trees(&[(tree, bad_enum)], &reflection, false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("NotAMaterial"), "{err}");
    }

    #[test]
    fn api_overlay_adds_future_class_and_enum() {
        let dir = std::env::temp_dir().join(format!("forge build api {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let api_file = dir.join(".forge-api.json");
        std::fs::write(
            &api_file,
            json!({
                "classes": {
                    "FutureWidget": {
                        "superclass": "GuiObject",
                        "properties": {
                            "CustomMode": { "engine": "Enum", "enum": "FutureMode" },
                            "Weight": { "engine": "float" }
                        }
                    }
                },
                "enums": {
                    "FutureMode": { "Alpha": 1, "Beta": 2 }
                }
            })
            .to_string(),
        )
        .unwrap();

        let reflection = Reflection::load(&dir, None).unwrap();
        let node = Node {
            id: 1,
            class: "FutureWidget".into(),
            name: "Panel".into(),
            properties: [
                ("CustomMode".into(), Value::Enum("Beta".into())),
                ("Weight".into(), Value::Float(0.75)),
            ]
            .into(),
            ..Default::default()
        };
        let files = layout::write(&node, reflection.schema()).unwrap();
        let round = layout::read(&files, reflection.schema()).unwrap();
        let tree = Tree {
            studio: vec!["StarterGui".into(), "Panel".into()],
            disk: "panel".into(),
            kind: Kind::Synced,
            ignore: Ignore::default(),
            places: None,
        };
        let built = build_from_trees(&[(tree, round)], &reflection, true).unwrap();
        let inst = built.dom.get_by_ref(built.roots[0]).unwrap();
        assert_eq!(prop(inst, "Weight"), Some(&Variant::Float32(0.75)));
        assert_eq!(
            prop(inst, "CustomMode"),
            Some(&Variant::Enum(Enum::from_u32(2)))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
